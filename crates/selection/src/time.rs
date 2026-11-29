use looment_images::{Analysis, CaptureTime, ExifSource, OffsetStatus};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Day {
    year: u16,
    month: u8,
    day: u8,
}

impl Day {
    pub const MIN: Self = Self {
        year: 1,
        month: 1,
        day: 1,
    };
    pub const MAX: Self = Self {
        year: u16::MAX,
        month: 12,
        day: 31,
    };

    pub fn new(year: u16, month: u8, day: u8) -> Option<Self> {
        (year > 0 && (1..=month_days(year, month)).contains(&day)).then_some(Self {
            year,
            month,
            day,
        })
    }

    pub fn ymd(self) -> (u16, u8, u8) {
        (self.year, self.month, self.day)
    }

    pub(crate) fn month(self) -> (u16, u8) {
        (self.year, self.month)
    }

    pub fn ordinal(self) -> u32 {
        let year = u32::from(self.year) - 1;
        let completed_months: u32 = (1..self.month)
            .map(|month| u32::from(month_days(self.year, month)))
            .sum();
        365 * year + year / 4 - year / 100 + year / 400 + completed_months + u32::from(self.day - 1)
    }
}

fn month_days(year: u16, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        _ => 0,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct CivilTime {
    day: Day,
    millis: u32,
    offset_minutes: Option<i16>,
}

impl CivilTime {
    pub fn new(day: Day, millis: u32, offset_minutes: Option<i16>) -> Option<Self> {
        (millis < 86_400_000
            && offset_minutes.is_none_or(|offset| (-1439..=1439).contains(&offset)))
        .then_some(Self {
            day,
            millis,
            offset_minutes,
        })
    }

    pub fn day(self) -> Day {
        self.day
    }

    pub fn millis(self) -> u32 {
        self.millis
    }

    pub fn offset_minutes(self) -> Option<i16> {
        self.offset_minutes
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Capture {
    Trusted(CivilTime),
    Unresolved,
}

impl Capture {
    pub fn from_analysis(analysis: &Analysis<'_>) -> Self {
        if let CaptureTime::Exif {
            source: ExifSource::Original,
            wall_time,
            offset_status,
        } = &analysis.capture
            && *offset_status != OffsetStatus::Invalid
            && let Some(day) = Day::new(wall_time.year, wall_time.month, wall_time.day)
        {
            let millis = (3_600 * u32::from(wall_time.hour)
                + 60 * u32::from(wall_time.minute)
                + u32::from(wall_time.second))
                * 1000
                + wall_time.nanosecond.unwrap_or(0) / 1_000_000;
            if let Some(time) = CivilTime::new(day, millis, wall_time.offset) {
                return Self::Trusted(time);
            }
        }
        Self::Unresolved
    }

    pub fn time(self) -> Option<CivilTime> {
        match self {
            Self::Trusted(time) => Some(time),
            Self::Unresolved => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Period {
    pub first: Day,
    pub last: Day,
}

impl Period {
    pub fn contains(self, day: Day) -> bool {
        (self.first..=self.last).contains(&day)
    }
}
