use looment_selection as engine;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{ChapterMark, ChapterSettings, Error, SlotChapter};

pub const MANIFEST_SEED_VERSION: u32 = 1;
pub const FEATURE_CONFIGURATION_VERSION: u32 = 1;
pub const PAGE_LIMIT: u32 = 500;
const ANCHOR_LIMIT: u16 = 32;
const SIMILAR_SCENE_DISTANCE: u8 = 6;

pub const VIDEO_FPS: u16 = 30;
pub const DEFAULT_PHOTO_DURATION_MS: u32 = 1000;
pub const MIN_PHOTO_DURATION_MS: u32 = 500;
pub const MAX_PHOTO_DURATION_MS: u32 = 10_000;
pub const DURATION_STEP_MS: u32 = 100;

pub const DEFAULT_SLIDE_DURATION_MS: u32 = 3000;
pub const MIN_SLIDE_DURATION_MS: u32 = 1000;
pub const MAX_SLIDE_DURATION_MS: u32 = 10_000;

pub const DEFAULT_TRANSITION_DURATION_MS: u32 = 500;
pub const MIN_TRANSITION_DURATION_MS: u32 = 200;
pub const MAX_TRANSITION_DURATION_MS: u32 = 1500;

pub const MAX_SLIDE_TITLE_CHARS: usize = 80;
pub const MAX_SLIDE_SUBTITLE_CHARS: usize = 120;
pub const MAX_CAPTION_CHARS: usize = 80;
pub const MAX_VIDEO_START_MS: u32 = 86_400_000;

/// Framing focus point in permille (`0..=1000` on each axis; `(500, 500)` is center).
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct FocusPoint {
    pub x: u16,
    pub y: u16,
}

impl FocusPoint {
    pub fn valid(self) -> bool {
        self.x <= 1000 && self.y <= 1000
    }
}

fn default_photo_duration_ms() -> u32 {
    DEFAULT_PHOTO_DURATION_MS
}

fn is_default_photo_duration_ms(value: &u32) -> bool {
    *value == DEFAULT_PHOTO_DURATION_MS
}

fn default_slide_duration_ms() -> u32 {
    DEFAULT_SLIDE_DURATION_MS
}

fn default_transition_duration_ms() -> u32 {
    DEFAULT_TRANSITION_DURATION_MS
}

fn is_default_transition_duration_ms(value: &u32) -> bool {
    *value == DEFAULT_TRANSITION_DURATION_MS
}

fn is_default_transition(value: &TransitionKind) -> bool {
    *value == TransitionKind::None
}

pub fn duration_ms_to_frames(duration_ms: u32) -> u64 {
    u64::from(duration_ms / DURATION_STEP_MS) * 3
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum TransitionKind {
    #[default]
    None,
    Crossfade,
    FadeBlack,
    SlideLeft,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum SlideTheme {
    #[default]
    Dark,
    Warm,
    Forest,
    PhotoBlur,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct TitleSlide {
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subtitle: String,
    #[serde(default = "default_slide_duration_ms")]
    pub duration_ms: u32,
    #[serde(default)]
    pub theme: SlideTheme,
}

impl TitleSlide {
    pub fn validate(&self) -> Result<(), Error> {
        if self.title.trim().is_empty()
            || self.title.contains('\0')
            || self.title.chars().count() > MAX_SLIDE_TITLE_CHARS
            || self.subtitle.contains('\0')
            || self.subtitle.chars().count() > MAX_SLIDE_SUBTITLE_CHARS
            || !(MIN_SLIDE_DURATION_MS..=MAX_SLIDE_DURATION_MS).contains(&self.duration_ms)
            || !self.duration_ms.is_multiple_of(DURATION_STEP_MS)
        {
            return Err(Error::InvalidSettings);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct ProjectId(pub i64);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct Revision(pub i64);

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct AssetKey {
    pub media_id: i64,
    pub revision_id: i64,
}

impl From<engine::ItemKey> for AssetKey {
    fn from(value: engine::ItemKey) -> Self {
        Self {
            media_id: value.media.0,
            revision_id: value.revision.0,
        }
    }
}

impl From<AssetKey> for engine::ItemKey {
    fn from(value: AssetKey) -> Self {
        Self {
            media: engine::MediaId(value.media_id),
            revision: engine::RevisionId(value.revision_id),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct ContentEvidence {
    pub byte_length: u64,
    pub sha256: [u8; 32],
    pub byte_variant: u32,
}

impl From<ContentEvidence> for engine::ExactContent {
    fn from(value: ContentEvidence) -> Self {
        Self {
            byte_length: value.byte_length,
            sha256: value.sha256,
            byte_variant: value.byte_variant,
        }
    }
}

impl From<engine::ExactContent> for ContentEvidence {
    fn from(value: engine::ExactContent) -> Self {
        Self {
            byte_length: value.byte_length,
            sha256: value.sha256,
            byte_variant: value.byte_variant,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct LocalDay {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

impl LocalDay {
    pub(crate) fn as_day(self) -> Option<engine::Day> {
        engine::Day::new(self.year, self.month, self.day)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct LocalCapture {
    pub day: LocalDay,
    pub millis: u32,
    pub offset_minutes: Option<i16>,
}

impl LocalCapture {
    pub(crate) fn as_civil(self) -> Option<engine::CivilTime> {
        engine::CivilTime::new(self.day.as_day()?, self.millis, self.offset_minutes)
    }
}

impl From<engine::CivilTime> for LocalCapture {
    fn from(value: engine::CivilTime) -> Self {
        let (year, month, day) = value.day().ymd();
        Self {
            day: LocalDay { year, month, day },
            millis: value.millis(),
            offset_minutes: value.offset_minutes(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum OutputLayout {
    Landscape1080p,
    Portrait1080p,
    Square1080p,
}

impl OutputLayout {
    pub fn dimensions(self) -> (u16, u16) {
        match self {
            Self::Landscape1080p => (1920, 1080),
            Self::Portrait1080p => (1080, 1920),
            Self::Square1080p => (1080, 1080),
        }
    }
}

/// How a photo whose shape differs from the video frame is placed.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum PhotoFit {
    #[default]
    Letterbox,
    BlurredBackground,
    Fill,
}

/// Optional slow zoom and pan over each photo.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum Motion {
    #[default]
    None,
    KenBurns,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// Picture quality and size of the exported MP4. The frames are composed in
/// 1080p; `Light` scales them to 720p for small files, `High` spends more bits.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum ExportQuality {
    Light,
    #[default]
    Standard,
    High,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum SelectionStyle {
    #[default]
    Balanced,
    Variety,
    PhotoCount,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProjectSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_ids: Option<Vec<String>>,
    pub name: String,
    pub first: Option<LocalDay>,
    pub last: Option<LocalDay>,
    pub target: u32,
    /// Optional hard caps, applied in addition to the chosen allocation style.
    pub per_month: Option<u32>,
    pub per_day: Option<u32>,
    pub per_event: Option<u32>,
    pub group_bursts: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub selection_style: SelectionStyle,
    #[serde(default, skip_serializing_if = "is_default")]
    pub prefer_people: bool,
    pub output: OutputLayout,
    #[serde(
        default = "default_photo_duration_ms",
        skip_serializing_if = "is_default_photo_duration_ms"
    )]
    pub photo_duration_ms: u32,
    #[serde(default, skip_serializing_if = "is_default_transition")]
    pub transition: TransitionKind,
    #[serde(
        default = "default_transition_duration_ms",
        skip_serializing_if = "is_default_transition_duration_ms"
    )]
    pub transition_duration_ms: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_capture_date: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening_slide: Option<TitleSlide>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ending_slide: Option<TitleSlide>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub photo_fit: PhotoFit,
    #[serde(default, skip_serializing_if = "is_default")]
    pub motion: Motion,
    /// Divider slides between photos (automatic by date, plus per-photo edits).
    #[serde(default, skip_serializing_if = "is_default")]
    pub chapters: ChapterSettings,
    /// Move the cuts between photos onto nearby beats of the BGM.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub beat_sync: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub export_quality: ExportQuality,
    /// Center `PhotoFit::Fill` crops around detected faces when available.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub smart_crop: bool,
    /// Keep original audio from video clips while automatically ducking the BGM.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub video_audio_mix: bool,
    /// Pair consecutive portrait photos side by side in 16:9 landscape movies.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pair_portrait_photos: bool,
}

impl ProjectSettings {
    pub fn new(name: String, first: Option<LocalDay>, last: Option<LocalDay>, target: u32) -> Self {
        Self {
            source_ids: None,
            name,
            first,
            last,
            target,
            per_month: None,
            per_day: None,
            per_event: None,
            group_bursts: true,
            selection_style: SelectionStyle::Balanced,
            prefer_people: false,
            output: OutputLayout::Landscape1080p,
            photo_duration_ms: DEFAULT_PHOTO_DURATION_MS,
            transition: TransitionKind::None,
            transition_duration_ms: DEFAULT_TRANSITION_DURATION_MS,
            show_capture_date: false,
            opening_slide: None,
            ending_slide: None,
            photo_fit: PhotoFit::Letterbox,
            motion: Motion::None,
            chapters: ChapterSettings::default(),
            beat_sync: false,
            export_quality: ExportQuality::Standard,
            smart_crop: false,
            video_audio_mix: false,
            pair_portrait_photos: false,
        }
    }

    pub(crate) fn to_engine(&self) -> Result<engine::Settings, Error> {
        let first = match self.first {
            Some(day) => day.as_day().ok_or(Error::InvalidSettings)?,
            None => engine::Day::MIN,
        };
        let last = match self.last {
            Some(day) => day.as_day().ok_or(Error::InvalidSettings)?,
            None => engine::Day::MAX,
        };
        if first > last
            || self.name.trim().is_empty()
            || self.name.contains('\0')
            || self.target == 0
            || !(MIN_PHOTO_DURATION_MS..=MAX_PHOTO_DURATION_MS).contains(&self.photo_duration_ms)
            || !self.photo_duration_ms.is_multiple_of(DURATION_STEP_MS)
            || !(MIN_TRANSITION_DURATION_MS..=MAX_TRANSITION_DURATION_MS)
                .contains(&self.transition_duration_ms)
            || !self.transition_duration_ms.is_multiple_of(DURATION_STEP_MS)
        {
            return Err(Error::InvalidSettings);
        }
        if let Some(slide) = &self.opening_slide {
            slide.validate()?;
        }
        if let Some(slide) = &self.ending_slide {
            slide.validate()?;
        }
        self.chapters.validate()?;
        Ok(engine::Settings {
            period: engine::Period { first, last },
            target: self.target,
            style: match self.selection_style {
                SelectionStyle::Balanced => engine::SelectionStyle::Balanced,
                SelectionStyle::Variety => engine::SelectionStyle::Variety,
                SelectionStyle::PhotoCount => engine::SelectionStyle::PhotoCount,
            },
            prefer_people: self.prefer_people,
            per_month: self.per_month,
            per_day: self.per_day.unwrap_or(u32::MAX),
            per_event: self.per_event.unwrap_or(u32::MAX),
            similarity: self
                .hash_gate()
                .map_or(engine::Similarity::Disabled, |gate| {
                    engine::Similarity::Hashes {
                        max_dhash: gate.max_dhash,
                        max_phash: gate.max_phash,
                    }
                }),
            max_anchors: ANCHOR_LIMIT,
            // "Pick the best of bursts and similar pictures" also folds the
            // same view shot again a few minutes later.
            similar_scenes: self.group_bursts.then_some(engine::SimilarScenes {
                max_dhash: SIMILAR_SCENE_DISTANCE,
                max_phash: SIMILAR_SCENE_DISTANCE,
            }),
            split_by_place: true,
        })
    }

    pub(crate) fn digest(&self, hash_gate: Option<HashGate>) -> Result<[u8; 32], Error> {
        let mut hash = Sha256::new();
        hash.update(b"looment-project-settings-v1\0");
        hash.update(serde_json::to_vec(&(self, hash_gate))?);
        Ok(hash.finalize().into())
    }

    pub(crate) fn hash_gate(&self) -> Option<HashGate> {
        self.group_bursts.then_some(HashGate {
            max_dhash: 4,
            max_phash: 4,
            candidate_limit: ANCHOR_LIMIT,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct HashGate {
    pub max_dhash: u8,
    pub max_phash: u8,
    pub candidate_limit: u16,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum RevisionKind {
    Created,
    Settings,
    Edits,
    Undo,
    Redo,
    Plan,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ProjectState {
    pub project: ProjectId,
    pub revision: Revision,
    pub kind: RevisionKind,
    pub settings: ProjectSettings,
    pub can_undo: bool,
    pub can_redo: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Decision {
    Include,
    Pin,
    Exclude,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum MediaEdit {
    Decision(Option<Decision>),
    Order(Option<u32>),
    Capture(Option<LocalCapture>),
    Event(Option<i64>),
    Caption(Option<String>),
    /// The divider before this photo: `None` follows the automatic rule.
    Chapter(Option<ChapterMark>),
    /// Per-photo/clip display duration override in ms (`None` follows project default).
    DurationMs(Option<u32>),
    /// Manual crop focus point in permille (`None` uses automatic smart crop or center).
    Focus(Option<FocusPoint>),
    /// Start offset in ms for video clip trimming (`None` cuts from the middle).
    VideoStartMs(Option<u32>),
    /// Whether to mix original video clip audio (`None` follows project default).
    VideoAudio(Option<bool>),
    Clear,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Edit {
    Media {
        base: AssetKey,
        change: MediaEdit,
    },
    ExcludeContent {
        evidence: ContentEvidence,
        exclude: bool,
    },
    SplitBurst {
        anchor: AssetKey,
        member: AssetKey,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ActiveMediaEdit {
    pub base: AssetKey,
    pub evidence: Option<ContentEvidence>,
    pub decision: Option<Decision>,
    pub order: Option<u32>,
    pub capture: Option<LocalCapture>,
    pub event: Option<i64>,
    #[serde(default)]
    pub burst_separated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chapter: Option<ChapterMark>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<FocusPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_start_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_audio: Option<bool>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct ActiveEdits {
    pub media: Vec<ActiveMediaEdit>,
    pub excluded_content: Vec<ContentEvidence>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum SlotReason {
    Pinned,
    Included,
    ManualOrder,
    TimeBin,
    RoundRobin,
    Undated,
}

impl SlotReason {
    pub fn code(self) -> &'static str {
        match self {
            Self::Pinned => "pinned",
            Self::Included => "included",
            Self::ManualOrder => "manual_order",
            Self::TimeBin => "time_bin",
            Self::RoundRobin => "round_robin",
            Self::Undated => "undated",
        }
    }
}

impl From<engine::SlotReason> for SlotReason {
    fn from(reason: engine::SlotReason) -> Self {
        match reason {
            engine::SlotReason::Pinned => Self::Pinned,
            engine::SlotReason::Included => Self::Included,
            engine::SlotReason::ManualOrder => Self::ManualOrder,
            engine::SlotReason::TimeBin => Self::TimeBin,
            engine::SlotReason::RoundRobin => Self::RoundRobin,
            engine::SlotReason::Undated => Self::Undated,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum SavedEvent {
    Inferred(AssetKey),
    Manual(i64),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Quality {
    pub sharpness: u16,
    pub exposure: u16,
    pub resolution: u16,
    pub high_frequency: u16,
    /// Saved before shake detection: treated as no shake.
    #[serde(default)]
    pub motion: u16,
}

impl From<engine::Metrics> for Quality {
    fn from(metrics: engine::Metrics) -> Self {
        Self {
            sharpness: metrics.sharpness,
            exposure: metrics.exposure,
            resolution: metrics.resolution,
            high_frequency: metrics.high_frequency,
            motion: metrics.motion,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct BurstMember {
    pub index: u32,
    pub asset: AssetKey,
    pub source: AssetKey,
    pub selected: bool,
    pub quality: Quality,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ManualProvenance {
    pub decision: Option<Decision>,
    pub order: Option<u32>,
    pub capture_overridden: bool,
    pub event_overridden: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub burst_separated: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub caption_overridden: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chapter_overridden: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub duration_overridden: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub focus_overridden: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub video_start_overridden: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub video_audio_overridden: bool,
}

impl From<&ActiveMediaEdit> for ManualProvenance {
    fn from(edit: &ActiveMediaEdit) -> Self {
        Self {
            decision: edit.decision,
            order: edit.order,
            capture_overridden: edit.capture.is_some(),
            event_overridden: edit.event.is_some(),
            burst_separated: edit.burst_separated,
            caption_overridden: edit.caption.is_some(),
            chapter_overridden: edit.chapter.is_some(),
            duration_overridden: edit.duration_ms.is_some(),
            focus_overridden: edit.focus.is_some(),
            video_start_overridden: edit.video_start_ms.is_some(),
            video_audio_overridden: edit.video_audio.is_some(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SavedSlot {
    pub slot: u32,
    pub selected: AssetKey,
    pub source: AssetKey,
    pub content: ContentEvidence,
    pub reason: SlotReason,
    pub manual: Option<ManualProvenance>,
    pub capture: Option<LocalCapture>,
    pub event: Option<SavedEvent>,
    pub burst_anchor: Option<AssetKey>,
    pub quality: Quality,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    /// The user's override of the divider before this photo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chapter_mark: Option<ChapterMark>,
    /// The divider shown before this photo when the plan was saved.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chapter: Option<SlotChapter>,
    /// Dividers shown before this slot (not counting its own).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub chapters_before: u32,
    /// Why the picture stood out. Absent in plans saved before it was recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<SlotDetail>,
    /// Per-slot display duration override in ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u32>,
    /// Manual crop focus point override (permille).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<FocusPoint>,
    /// Start offset in ms for video clip trimming.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_start_ms: Option<u32>,
    /// Override for mixing original video clip audio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_audio: Option<bool>,
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

/// Description of an automatic choice, shown next to it in the app.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub struct SlotDetail {
    /// Pictures this choice stands for (its burst and similar compositions).
    pub group_size: u32,
    /// Bursts of similar compositions folded into the group (1 = none).
    pub similar_scenes: u16,
    /// Candidates in the same scene after folding; 0 when undated.
    pub scene_choices: u32,
    /// A higher-scoring but shaken picture of the group was passed over.
    pub avoided_shake: bool,
    /// Picked with the people preference and shows people prominently.
    pub people: bool,
    /// The scene began where the camera moved to another place.
    pub new_place: bool,
}

impl From<engine::SlotDetail> for SlotDetail {
    fn from(detail: engine::SlotDetail) -> Self {
        Self {
            group_size: detail.group_size,
            similar_scenes: detail.similar_scenes,
            scene_choices: detail.scene_choices,
            avoided_shake: detail.avoided_shake,
            people: detail.people,
            new_place: detail.new_place,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub enum NoticeKind {
    MissingTarget,
    StaleRevision,
    CompetingEdits,
    Unavailable,
    NeedsAnalysis,
    IncompatibleFeatures,
    ContentChanged,
    OutsidePeriod,
    ContentExcluded,
    DuplicateContent,
    BurstCap,
    EventCap,
    DayCap,
    MonthCap,
    TotalCap,
    OrderConflict,
    OrderOutOfRange,
    UnresolvedDate,
    LowTexture,
    CandidateLimit { omitted: u64 },
    Ambiguous,
    ExactCopy { source: AssetKey },
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct PlanNotice {
    pub target: AssetKey,
    pub kind: NoticeKind,
    pub blocks_export: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PagedNotice {
    pub index: u32,
    pub notice: PlanNotice,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Versions {
    pub algorithm: String,
    pub normalization: String,
    pub image_hash: String,
    pub metric: String,
    pub feature_configuration: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PlanHeader {
    pub project: ProjectId,
    pub revision: Revision,
    pub versions: Versions,
    pub hash_gate: Option<HashGate>,
    pub settings_sha256: [u8; 32],
    pub catalog_sha256: [u8; 32],
    pub output: OutputLayout,
    pub slot_count: u32,
    pub notice_count: u32,
    pub blocking_notices: u32,
    pub unresolved_dates: u32,
    pub unavailable: u32,
    pub pending_features: u32,
    pub unfilled: u32,
    pub comparisons: u64,
    pub max_comparisons_per_item: u16,
    pub omitted_anchors: u64,
    pub capped_items: u32,
    /// Divider slides in the saved play order.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub chapter_count: u32,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ManifestAsset {
    pub slot: u32,
    pub selected: AssetKey,
    pub source: AssetKey,
    pub content: ContentEvidence,
    pub reason: SlotReason,
    pub manual: Option<ManualProvenance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture: Option<LocalCapture>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    /// Divider slide shown before this photo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chapter: Option<SlotChapter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focus: Option<FocusPoint>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_start_ms: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video_audio: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ManifestSeed {
    pub schema_version: u32,
    pub project: ProjectId,
    pub project_revision: Revision,
    pub selection_revision: Revision,
    pub settings_sha256: [u8; 32],
    pub catalog_sha256: [u8; 32],
    pub versions: Versions,
    pub hash_gate: Option<HashGate>,
    pub output: OutputLayout,
    pub fps: u16,
    pub frames_per_asset: u16,
    pub frame_count: u64,
    #[serde(
        default = "default_photo_duration_ms",
        skip_serializing_if = "is_default_photo_duration_ms"
    )]
    pub photo_duration_ms: u32,
    #[serde(default, skip_serializing_if = "is_default_transition")]
    pub transition: TransitionKind,
    #[serde(
        default = "default_transition_duration_ms",
        skip_serializing_if = "is_default_transition_duration_ms"
    )]
    pub transition_duration_ms: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_capture_date: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opening_slide: Option<TitleSlide>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ending_slide: Option<TitleSlide>,
    #[serde(default, skip_serializing_if = "is_default")]
    pub photo_fit: PhotoFit,
    #[serde(default, skip_serializing_if = "is_default")]
    pub motion: Motion,
    #[serde(default, skip_serializing_if = "is_default")]
    pub chapters: ChapterSettings,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub beat_sync: bool,
    #[serde(default, skip_serializing_if = "is_default")]
    pub export_quality: ExportQuality,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub smart_crop: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub video_audio_mix: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pair_portrait_photos: bool,
    pub assets: Vec<ManifestAsset>,
}
