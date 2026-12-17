//! ADR IDs: the UTC minute an ADR was written in, `YYYYMMDD-HHMM`, or the four-digit number of
//! an ADR written before IDs were minutes, `0000` to `0043`.
//!
//! Every parser of ADR IDs reads them here: tidy's ADR rules, the index, the references check
//! and the `adr clashes` check on each pull request.

use std::fmt;
use std::ops::RangeInclusive;

/// The numbers of the ADRs written before IDs were minutes. Nothing new gets a number: the
/// gaps were never used, and a number above them would clash on parallel branches again.
pub const LEGACY_NUMBERS: [RangeInclusive<u32>; 3] = [0..=15, 17..=23, 32..=43];

/// Digits in a legacy number.
const LEGACY_DIGITS: usize = 4;

/// Digits in the date of a stamp, `YYYYMMDD`.
const DATE_DIGITS: usize = 8;

/// Digits in the time of a stamp, `HHMM`.
const TIME_DIGITS: usize = 4;

/// The earliest year a stamp may name: ADR IDs became minutes in 2026.
const YEAR_MIN: u32 = 2026;

/// Seconds in a day, by which `from_unix_seconds` splits epoch seconds into days and the time
/// of day.
const SECONDS_PER_DAY: u64 = 86_400;

/// Seconds from the Unix epoch to 10000-01-01, the first minute a stamp cannot name.
const SECONDS_BEFORE_YEAR_10000: u64 = 253_402_300_800;

/// The ID of one ADR. Legacy numbers sort before stamps, and stamps sort by time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AdrId {
    /// `NNNN`: an ADR written before IDs were minutes.
    Legacy(u32),
    /// `YYYYMMDD-HHMM`: the UTC minute the ADR was written in.
    Stamp(Stamp),
}

/// A UTC minute, from 2026 on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Stamp {
    /// The year, from [`YEAR_MIN`] to 9999.
    year: u32,
    /// The month, from 1 to 12.
    month: u32,
    /// The day of the month, from 1.
    day: u32,
    /// The hour of the day, from 0 to 23.
    hour: u32,
    /// The minute of the hour, from 0 to 59.
    minute: u32,
}

/// A calendar date, as written, not yet checked: [`Stamp::new`] checks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Date {
    /// The year.
    pub year: u32,
    /// The month, from 1.
    pub month: u32,
    /// The day of the month, from 1.
    pub day: u32,
}

/// A time of day to the minute, as written, not yet checked: [`Stamp::new`] checks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeOfDay {
    /// The hour, from 0.
    pub hour: u32,
    /// The minute of the hour, from 0.
    pub minute: u32,
}

/// What an `ADR-` reference names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reference {
    /// A well-formed ID, which may or may not have a file.
    WellFormed(AdrId),
    /// Digits that form no ID, such as `123`, or `20261340-1200` with its thirteenth month.
    Malformed,
}

impl Stamp {
    /// The stamp for this calendar minute, or `None` if no such minute exists or it lies
    /// outside the years [`YEAR_MIN`] to 9999, the last that four digits can write.
    #[must_use]
    pub fn new(date: Date, time: TimeOfDay) -> Option<Self> {
        let Date { year, month, day } = date;
        let TimeOfDay { hour, minute } = time;
        let is_valid = (YEAR_MIN..=9999).contains(&year)
            && (1..=12).contains(&month)
            && (1..=days_in_month(date)).contains(&day)
            && hour < 24
            && minute < 60;
        is_valid.then_some(Self { year, month, day, hour, minute })
    }

    /// The minute that `seconds` after the Unix epoch falls in, or `None` if it lies outside the
    /// years [`YEAR_MIN`] to 9999: the clock is wrong.
    #[must_use]
    pub fn from_unix_seconds(seconds: u64) -> Option<Self> {
        if seconds >= SECONDS_BEFORE_YEAR_10000 {
            return None;
        }
        let (year, month, day) = civil_from_days(seconds.div_euclid(SECONDS_PER_DAY));
        let of_day = seconds.rem_euclid(SECONDS_PER_DAY);
        let hour = u32::try_from(of_day.div_euclid(3600)).expect("an hour of the day fits in u32");
        let minute =
            u32::try_from(of_day.rem_euclid(3600).div_euclid(60)).expect("a minute fits in u32");
        Self::new(Date { year, month, day }, TimeOfDay { hour, minute })
    }

    /// The minute after this one, carried into the hour, day, month and year as needed.
    #[must_use]
    pub fn next_minute(self) -> Self {
        let Self { mut year, mut month, mut day, mut hour, mut minute } = self;
        minute += 1;
        if minute == 60 {
            (minute, hour) = (0, hour + 1);
        }
        if hour == 24 {
            (hour, day) = (0, day + 1);
        }
        if day > days_in_month(Date { year, month, day }) {
            (day, month) = (1, month + 1);
        }
        if month == 13 {
            (month, year) = (1, year + 1);
        }
        let next = Self::new(Date { year, month, day }, TimeOfDay { hour, minute })
            .expect("the next minute exists");
        assert!(next > self, "the next minute is later");
        next
    }

    /// The date as `YYYY-MM-DD`, for an ADR's `Date` line.
    #[must_use]
    pub fn date(self) -> String {
        format!("{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

impl AdrId {
    /// The ID of an ADR file name: `NNNN-<slug>.md` or `YYYYMMDD-HHMM-<slug>.md`, with any
    /// slug. `None` for any other name. Whether the number is one of [`LEGACY_NUMBERS`] and
    /// the slug well formed is for the rule `adr-id` to say.
    #[must_use]
    pub fn of_file_name(name: &str) -> Option<Self> {
        let stem = name.strip_suffix(".md")?;
        let (adr_id, rest) = parse_prefix(stem)?;
        rest.starts_with('-').then_some(adr_id)
    }

    /// The slug of an ADR file name: what follows the ID and its dash, before `.md`.
    #[must_use]
    pub fn slug_of_file_name(name: &str) -> Option<&str> {
        let stem = name.strip_suffix(".md")?;
        let (_, rest) = parse_prefix(stem)?;
        rest.strip_prefix('-')
    }

    /// True for a stamp, and for a legacy number that an ADR had before IDs were minutes.
    #[must_use]
    pub fn is_assignable(self) -> bool {
        match self {
            Self::Legacy(number) => LEGACY_NUMBERS.iter().any(|range| range.contains(&number)),
            Self::Stamp(_) => true,
        }
    }
}

impl fmt::Display for AdrId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Legacy(number) => write!(f, "{number:04}"),
            Self::Stamp(stamp) => write!(
                f,
                "{:04}{:02}{:02}-{:02}{:02}",
                stamp.year, stamp.month, stamp.day, stamp.hour, stamp.minute
            ),
        }
    }
}

/// True for a slug: lower-case letters, digits and single dashes between them.
#[must_use]
pub fn is_slug(slug: &str) -> bool {
    slug.split('-').all(|word| {
        !word.is_empty()
            && word.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    })
}

/// What the text after `ADR-` names: `None` if it does not start with a digit, so that
/// placeholders such as `ADR-NNNN` are no reference.
#[must_use]
pub fn reference_after(text: &str) -> Option<Reference> {
    if !text.starts_with(|character: char| character.is_ascii_digit()) {
        return None;
    }
    Some(
        parse_prefix(text)
            .map_or(Reference::Malformed, |(adr_id, _)| Reference::WellFormed(adr_id)),
    )
}

/// Reads an ID at the start of `text`: a stamp, `YYYYMMDD-HHMM`, or else a legacy number of
/// exactly four digits. Returns the ID and the text after it. Each run of digits is read whole
/// and must have exactly its length, so the text after the ID never starts with a digit.
fn parse_prefix(text: &str) -> Option<(AdrId, &str)> {
    let digits = text.bytes().take_while(u8::is_ascii_digit).count();
    if digits == DATE_DIGITS {
        let (date, rest) = text.split_at(DATE_DIGITS);
        let time_text = rest.strip_prefix('-')?;
        let time_digits = time_text.bytes().take_while(u8::is_ascii_digit).count();
        if time_digits != TIME_DIGITS {
            return None;
        }
        let (time, after) = time_text.split_at(TIME_DIGITS);
        let field = |part: &str, from: usize, end: usize| part.get(from..end)?.parse::<u32>().ok();
        let stamp = Stamp::new(
            Date { year: field(date, 0, 4)?, month: field(date, 4, 6)?, day: field(date, 6, 8)? },
            TimeOfDay { hour: field(time, 0, 2)?, minute: field(time, 2, 4)? },
        )?;
        return Some((AdrId::Stamp(stamp), after));
    }
    if digits == LEGACY_DIGITS {
        let (number, rest) = text.split_at(LEGACY_DIGITS);
        return Some((AdrId::Legacy(number.parse().ok()?), rest));
    }
    None
}

/// Days in the month of `date`, in the Gregorian calendar: its day plays no part.
fn days_in_month(date: Date) -> u32 {
    let Date { year, month, .. } = date;
    let is_leap = (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400);
    match month {
        2 if is_leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The calendar date of day `days` after the Unix epoch (Howard Hinnant's `civil_from_days`,
/// for days on or after the epoch).
fn civil_from_days(days: u64) -> (u32, u32, u32) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era = (
        // #[gamma::skip(literal.int_decrement, reason = "equivalent: .div_euclid(365) absorbs it")]
        day_of_era - day_of_era.div_euclid(1460) + day_of_era.div_euclid(36_524)
            - day_of_era.div_euclid(146_096)
    )
    .div_euclid(365);
    let day_of_year =
        day_of_era - (365 * year_of_era + year_of_era.div_euclid(4) - year_of_era.div_euclid(100));
    let month_from_march = (5 * day_of_year + 2).div_euclid(153);
    let day = day_of_year - (153 * month_from_march + 2).div_euclid(5) + 1;
    let month = if month_from_march < 10 { month_from_march + 3 } else { month_from_march - 9 };
    let year = year_of_era + era * 400 + u64::from(month <= 2);
    let narrow = |value: u64| u32::try_from(value).expect("calendar fields fit in u32");
    let date = (narrow(year), narrow(month), narrow(day));
    assert!((1..=12).contains(&date.1), "a calendar date");
    assert!((1..=31).contains(&date.2), "a calendar date");
    date
}

#[cfg(test)]
mod tests {
    use super::{AdrId, Date, Reference, Stamp, TimeOfDay, is_slug, reference_after};

    /// The stamp of `[year, month, day]` at `[hour, minute]`, if that minute exists.
    fn stamp_if_valid(date: [u32; 3], time: [u32; 2]) -> Option<Stamp> {
        let [year, month, day] = date;
        let [hour, minute] = time;
        Stamp::new(Date { year, month, day }, TimeOfDay { hour, minute })
    }

    /// As [`stamp_if_valid`], for a minute that exists.
    fn stamp(date: [u32; 3], time: [u32; 2]) -> Stamp {
        stamp_if_valid(date, time).expect("a valid minute")
    }

    // Goal: both forms of file name give their ID and slug; anything else gives none.
    #[test]
    fn file_names_give_their_id() {
        let parse = AdrId::of_file_name;
        assert_eq!(parse("0013-lint-table-refinements.md"), Some(AdrId::Legacy(13)));
        assert_eq!(
            parse("20261128-1903-adr-ids.md"),
            Some(AdrId::Stamp(stamp([2026, 11, 28], [19, 3])))
        );
        assert_eq!(AdrId::slug_of_file_name("20261128-1903-adr-ids.md"), Some("adr-ids"));
        assert_eq!(AdrId::slug_of_file_name("0013-x.md"), Some("x"));
        for name in ["README.md", "13-x.md", "0013_x.md", "abcd-x.md", "0013-x.txt", "00013-x.md"] {
            assert_eq!(parse(name), None, "{name}");
        }
        for name in ["20261128-x.md", "20261128-190-x.md", "20261128-1903x.md", "2026112-1903-x.md"]
        {
            assert_eq!(parse(name), None, "{name}");
        }
        assert_eq!(parse("20261131-1903-x.md"), None, "November has 30 days");
        assert_eq!(parse("20261128-2400-x.md"), None, "hours end at 23");
        assert_eq!(parse("20261128-1960-x.md"), None, "minutes end at 59");
        assert_eq!(parse("20251128-1903-x.md"), None, "stamps start in 2026");
    }

    // Goal: IDs print as they are written, legacy numbers sort before stamps, and stamps sort by
    // time.
    #[test]
    fn ids_print_and_sort() {
        let early = AdrId::Stamp(stamp([2026, 11, 28], [19, 3]));
        let late = AdrId::Stamp(stamp([2027, 1, 1], [0, 0]));
        assert_eq!(AdrId::Legacy(7).to_string(), "0007");
        assert_eq!(early.to_string(), "20261128-1903");
        assert_eq!(late.to_string(), "20270101-0000");
        assert!(AdrId::Legacy(43) < early, "legacy, then by time");
        assert!(early < late, "legacy, then by time");
        assert!(AdrId::Legacy(7) < AdrId::Legacy(13));
    }

    // Goal: only the numbers that ADRs had before IDs were minutes are assignable, never a gap
    // or a number above them.
    #[test]
    fn legacy_numbers_are_closed() {
        for number in [0, 15, 17, 23, 32, 43] {
            assert!(AdrId::Legacy(number).is_assignable(), "{number}");
        }
        for number in [16, 24, 31, 44, 9999] {
            assert!(!AdrId::Legacy(number).is_assignable(), "{number}");
        }
        assert!(AdrId::Stamp(stamp([2026, 11, 28], [19, 3])).is_assignable());
    }

    // Goal: a minute rolls over into the next hour, day, month and year, and February knows leap
    // years.
    #[test]
    fn the_next_minute_rolls_over() {
        assert_eq!(stamp([2026, 11, 28], [19, 3]).next_minute(), stamp([2026, 11, 28], [19, 4]));
        assert_eq!(stamp([2026, 11, 28], [19, 59]).next_minute(), stamp([2026, 11, 28], [20, 0]));
        assert_eq!(stamp([2026, 11, 28], [23, 59]).next_minute(), stamp([2026, 11, 29], [0, 0]));
        assert_eq!(stamp([2026, 11, 30], [23, 59]).next_minute(), stamp([2026, 12, 1], [0, 0]));
        assert_eq!(stamp([2026, 12, 31], [23, 59]).next_minute(), stamp([2027, 1, 1], [0, 0]));
        assert_eq!(stamp([2028, 2, 28], [23, 59]).next_minute(), stamp([2028, 2, 29], [0, 0]));
        assert_eq!(stamp([2027, 2, 28], [23, 59]).next_minute(), stamp([2027, 3, 1], [0, 0]));
        assert_eq!(stamp_if_valid([2100, 2, 29], [0, 0]), None, "2100 is no leap year");
        assert!(stamp_if_valid([2400, 2, 29], [0, 0]).is_some(), "2400 is one");
    }

    // Goal: Unix time converts to the UTC minute, across days, months, leap days, a century that
    // is no leap year and the end of a 400-year cycle, and a clock before 2026 or past 9999 gives
    // no stamp instead of a panic.
    #[test]
    fn unix_seconds_give_the_utc_minute() {
        let stamp_of = Stamp::from_unix_seconds;
        assert_eq!(stamp_of(1_795_892_580), Some(stamp([2026, 11, 28], [19, 3])));
        assert_eq!(stamp_of(1_795_892_639), Some(stamp([2026, 11, 28], [19, 3])));
        assert_eq!(stamp_of(1_767_225_600), Some(stamp([2026, 1, 1], [0, 0])));
        assert_eq!(stamp_of(1_835_395_200), Some(stamp([2028, 2, 29], [0, 0])));
        assert_eq!(stamp_of(4_116_700_800), Some(stamp([2100, 6, 15], [0, 0])), "2100");
        assert_eq!(stamp_of(1_774_915_200), Some(stamp([2026, 3, 31], [0, 0])), "a month's end");
        assert_eq!(stamp_of(1_782_864_000), Some(stamp([2026, 7, 1], [0, 0])), "a month's start");
        assert_eq!(stamp_of(4_107_542_400), Some(stamp([2100, 3, 1], [0, 0])), "after 2100-02-28");
        assert_eq!(stamp_of(13_574_563_200), Some(stamp([2400, 2, 29], [0, 0])), "a cycle's end");
        assert_eq!(stamp_of(13_574_649_600), Some(stamp([2400, 3, 1], [0, 0])), "a cycle's start");
        assert_eq!(stamp_of(253_402_300_799), Some(stamp([9999, 12, 31], [23, 59])));
        assert_eq!(stamp_of(1_767_225_599), None, "2025");
        assert_eq!(stamp_of(0), None, "1970");
        assert_eq!(stamp_of(253_402_300_800), None, "10000");
        assert_eq!(stamp_of(u64::MAX), None, "far past 9999");
        assert_eq!(stamp([2026, 3, 9], [1, 2]).date(), "2026-03-09");
    }

    // Goal: the text after `ADR-` is a reference only if it starts with a digit, and digits that
    // form no ID are malformed.
    #[test]
    fn references_are_read_after_the_prefix() {
        let reference_of = |text: &str| reference_after(text);
        assert_eq!(reference_of("0022's rule"), Some(Reference::WellFormed(AdrId::Legacy(22))));
        assert_eq!(reference_of("0022"), Some(Reference::WellFormed(AdrId::Legacy(22))));
        let stamped = AdrId::Stamp(stamp([2026, 11, 28], [19, 3]));
        assert_eq!(reference_of("20261128-1903, point 2"), Some(Reference::WellFormed(stamped)));
        assert_eq!(reference_of("NNNN"), None, "a placeholder");
        assert_eq!(reference_of("YYYYMMDD-HHMM"), None, "a placeholder");
        let malformed_ids = [
            "123",
            "00221",
            "12345",
            "20261128",
            "20261128-19031",
            "20261201-15170",
            "202612011-1517",
            "20261340-1200",
        ];
        for malformed in malformed_ids {
            assert_eq!(reference_of(malformed), Some(Reference::Malformed), "{malformed}");
        }
    }

    // Goal: a slug is lower-case words joined by single dashes.
    #[test]
    fn slugs_are_lower_case_words() {
        for slug in ["adr-ids", "x", "a1-b2"] {
            assert!(is_slug(slug), "{slug}");
        }
        for slug in ["", "-a", "a-", "a--b", "Adr", "a_b", "a b", "a.md"] {
            assert!(!is_slug(slug), "{slug}");
        }
    }
}
