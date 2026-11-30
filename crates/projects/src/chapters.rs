//! Chapter dividers: title slides placed before a photo in the play order.
//!
//! Automatic dividers follow the capture dates of the saved play order
//! (a new day or month starts a chapter). A per-photo edit can replace the
//! automatic text, hide an automatic divider, or add a divider anywhere.

use serde::{Deserialize, Serialize};

use crate::{
    DURATION_STEP_MS, Error, LocalDay, MAX_SLIDE_SUBTITLE_CHARS, MAX_SLIDE_TITLE_CHARS, SavedSlot,
    SlideTheme,
};

pub const DEFAULT_CHAPTER_DURATION_MS: u32 = 2000;
pub const MIN_CHAPTER_DURATION_MS: u32 = 1000;
pub const MAX_CHAPTER_DURATION_MS: u32 = 10_000;

fn default_chapter_duration_ms() -> u32 {
    DEFAULT_CHAPTER_DURATION_MS
}

fn is_default_chapter_duration_ms(value: &u32) -> bool {
    *value == DEFAULT_CHAPTER_DURATION_MS
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// Where automatic dividers go.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub enum ChapterMode {
    /// Only dividers the user added.
    #[default]
    None,
    /// "8月12日" whenever the capture day changes.
    Date,
    /// "2日目" whenever the capture day changes, counted from the earliest day.
    DayNumber,
    /// "8月" whenever the capture month changes.
    Month,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ChapterSettings {
    #[serde(default, skip_serializing_if = "is_default")]
    pub mode: ChapterMode,
    #[serde(
        default = "default_chapter_duration_ms",
        skip_serializing_if = "is_default_chapter_duration_ms"
    )]
    pub duration_ms: u32,
    #[serde(default, skip_serializing_if = "is_default")]
    pub theme: SlideTheme,
}

impl Default for ChapterSettings {
    fn default() -> Self {
        Self {
            mode: ChapterMode::None,
            duration_ms: DEFAULT_CHAPTER_DURATION_MS,
            theme: SlideTheme::Dark,
        }
    }
}

impl ChapterSettings {
    pub fn validate(&self) -> Result<(), Error> {
        if !(MIN_CHAPTER_DURATION_MS..=MAX_CHAPTER_DURATION_MS).contains(&self.duration_ms)
            || !self.duration_ms.is_multiple_of(DURATION_STEP_MS)
        {
            return Err(Error::InvalidSettings);
        }
        Ok(())
    }
}

/// A per-photo override of the divider shown before that photo.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum ChapterMark {
    /// No divider here, even if the automatic rule would place one.
    Hidden,
    /// A divider with this text, replacing any automatic one.
    Title {
        title: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        subtitle: String,
    },
}

impl ChapterMark {
    pub fn valid(&self) -> bool {
        match self {
            Self::Hidden => true,
            Self::Title { title, subtitle } => {
                !title.trim().is_empty()
                    && !title.contains('\0')
                    && title.chars().count() <= MAX_SLIDE_TITLE_CHARS
                    && !subtitle.contains('\0')
                    && subtitle.chars().count() <= MAX_SLIDE_SUBTITLE_CHARS
            }
        }
    }
}

/// The divider resolved for one slot of a saved plan.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct SlotChapter {
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subtitle: String,
    /// True when the text comes from the automatic rule.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto: bool,
}

const WEEKDAYS: [&str; 7] = ["月", "火", "水", "木", "金", "土", "日"];

fn ordinal(day: LocalDay) -> Option<u32> {
    day.as_day().map(|day| day.ordinal())
}

/// Weekday of a valid day; 0001-01-01 (ordinal 0) is a Monday.
fn weekday(day: LocalDay) -> Option<&'static str> {
    ordinal(day).map(|value| WEEKDAYS[(value % 7) as usize])
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Key {
    Day(LocalDay),
    Month(u16, u8),
}

/// Resolve the divider before each slot. `items` holds each slot's capture
/// day (if known) and the user's override for that photo, in play order.
///
/// Automatic dividers appear only when the plan spans at least two days (or
/// months), at the first dated photo and wherever the date changes. Photos
/// without a date continue the chapter before them.
pub fn resolve_chapters(
    mode: ChapterMode,
    items: &[(Option<LocalDay>, Option<&ChapterMark>)],
) -> Vec<Option<SlotChapter>> {
    let key = |day: LocalDay| match mode {
        ChapterMode::None => None,
        ChapterMode::Date | ChapterMode::DayNumber => Some(Key::Day(day)),
        ChapterMode::Month => Some(Key::Month(day.year, day.month)),
    };
    let dated: Vec<LocalDay> = items
        .iter()
        .filter_map(|(day, _)| day.filter(|day| ordinal(*day).is_some()))
        .collect();
    let distinct = {
        let mut keys: Vec<_> = dated.iter().filter_map(|&day| key(day)).collect();
        keys.dedup();
        let first = keys.first().copied();
        keys.iter().any(|&other| Some(other) != first)
    };
    let earliest = dated.iter().filter_map(|&day| ordinal(day)).min();

    let mut previous: Option<Key> = None;
    items
        .iter()
        .map(|(day, mark)| {
            let day = day.filter(|day| ordinal(*day).is_some());
            let current = day.and_then(key);
            let automatic = match (distinct, day, current) {
                (true, Some(day), Some(current)) if previous != Some(current) => {
                    Some(auto_text(mode, day, earliest))
                }
                _ => None,
            };
            if current.is_some() {
                previous = current;
            }
            match mark {
                Some(ChapterMark::Hidden) => None,
                Some(ChapterMark::Title { title, subtitle }) => Some(SlotChapter {
                    title: title.clone(),
                    subtitle: subtitle.clone(),
                    auto: false,
                }),
                None => automatic.map(|(title, subtitle)| SlotChapter {
                    title,
                    subtitle,
                    auto: true,
                }),
            }
        })
        .collect()
}

/// Fill each saved slot's resolved divider and the count of dividers before it.
pub(crate) fn assign_chapters(slots: &mut [SavedSlot], mode: ChapterMode) {
    let items: Vec<_> = slots
        .iter()
        .map(|slot| (slot.capture.map(|c| c.day), slot.chapter_mark.as_ref()))
        .collect();
    let chapters = resolve_chapters(mode, &items);
    let mut before = 0_u32;
    for (slot, chapter) in slots.iter_mut().zip(chapters) {
        slot.chapters_before = before;
        before += u32::from(chapter.is_some());
        slot.chapter = chapter;
    }
}

fn auto_text(mode: ChapterMode, day: LocalDay, earliest: Option<u32>) -> (String, String) {
    let weekday = weekday(day).unwrap_or("");
    match mode {
        ChapterMode::DayNumber => {
            let number = ordinal(day)
                .zip(earliest)
                .map_or(1, |(value, first)| value.saturating_sub(first) + 1);
            (
                format!("{number}日目"),
                format!("{}月{}日（{weekday}）", day.month, day.day),
            )
        }
        ChapterMode::Month => (format!("{}月", day.month), format!("{}年", day.year)),
        ChapterMode::Date | ChapterMode::None => (
            format!("{}月{}日", day.month, day.day),
            format!("{}年・{weekday}曜日", day.year),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(year: u16, month: u8, day: u8) -> Option<LocalDay> {
        Some(LocalDay { year, month, day })
    }

    fn titles(chapters: &[Option<SlotChapter>]) -> Vec<Option<&str>> {
        chapters
            .iter()
            .map(|chapter| chapter.as_ref().map(|c| c.title.as_str()))
            .collect()
    }

    #[test]
    fn date_mode_marks_each_new_day() {
        let items = [
            (day(2026, 8, 12), None),
            (day(2026, 8, 12), None),
            (None, None),
            (day(2026, 8, 13), None),
        ];
        let chapters = resolve_chapters(ChapterMode::Date, &items);
        assert_eq!(
            titles(&chapters),
            [Some("8月12日"), None, None, Some("8月13日")]
        );
        let first = chapters[0].as_ref().unwrap();
        // 2026-08-12 is a Wednesday.
        assert_eq!(first.subtitle, "2026年・水曜日");
        assert!(first.auto);
    }

    #[test]
    fn day_numbers_count_calendar_days_from_the_earliest() {
        let items = [
            (day(2026, 8, 12), None),
            (day(2026, 8, 14), None),
            (day(2026, 8, 13), None),
        ];
        let chapters = resolve_chapters(ChapterMode::DayNumber, &items);
        assert_eq!(
            titles(&chapters),
            [Some("1日目"), Some("3日目"), Some("2日目")]
        );
        assert_eq!(chapters[1].as_ref().unwrap().subtitle, "8月14日（金）");
    }

    #[test]
    fn a_single_day_or_month_gets_no_automatic_dividers() {
        let items = [(day(2026, 8, 12), None), (day(2026, 8, 12), None)];
        assert_eq!(
            titles(&resolve_chapters(ChapterMode::Date, &items)),
            [None, None]
        );
        let items = [(day(2026, 8, 1), None), (day(2026, 8, 31), None)];
        assert_eq!(
            titles(&resolve_chapters(ChapterMode::Month, &items)),
            [None, None]
        );
    }

    #[test]
    fn overrides_replace_hide_or_add_dividers() {
        let hidden = ChapterMark::Hidden;
        let custom = ChapterMark::Title {
            title: "海へ".into(),
            subtitle: String::new(),
        };
        let items = [
            (day(2026, 8, 12), Some(&hidden)),
            (day(2026, 8, 12), Some(&custom)),
            (day(2026, 8, 13), None),
        ];
        let chapters = resolve_chapters(ChapterMode::Date, &items);
        assert_eq!(titles(&chapters), [None, Some("海へ"), Some("8月13日")]);
        assert!(!chapters[1].as_ref().unwrap().auto);
        // Manual dividers also work without an automatic mode.
        let chapters = resolve_chapters(ChapterMode::None, &items);
        assert_eq!(titles(&chapters), [None, Some("海へ"), None]);
    }

    #[test]
    fn settings_validate_duration() {
        let mut settings = ChapterSettings::default();
        assert!(settings.validate().is_ok());
        settings.duration_ms = 900;
        assert!(settings.validate().is_err());
        settings.duration_ms = 1050;
        assert!(settings.validate().is_err());
    }
}
