//! Times: whole milliseconds of UTC, the same in every pDigger Outdoors SDK (SDK-DESIGN.md, 5.1).

use std::fmt;
use std::ops::{Add, Sub};
use std::str::FromStr;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::error::{ErrorCode, OutdoorsError, Result};
use crate::json::strip;

const DAY_MS: i64 = 86_400_000;
/// 0001-01-01T00:00:00.000Z and 9999-12-31T23:59:59.999Z, the first and the last time there is.
const FIRST_MS: i64 = -62_135_596_800_000;
const LAST_MS: i64 = 253_402_300_799_999;
/// 0001-01-02 and 9999-12-30, the first and the last time that can be asked for.
const EARLIEST_MS: i64 = FIRST_MS + DAY_MS;
const LATEST_MS: i64 = LAST_MS + 1 - 2 * DAY_MS;

/// A time: a whole number of milliseconds of UTC, from year 1 to year 9999.
///
/// The API writes it as `2026-12-03T05:31:20.250Z`; so does `to_string()`. A result before year 1 or after year 9999 is
/// the first or the last time there is.
///
/// ```
/// use std::time::Duration;
/// use pdigger_outdoors_sdk::DateTime;
///
/// let t: DateTime = "2026-12-03T05:31:20Z".parse()?;
/// assert_eq!((t + Duration::from_millis(250)).to_string(), "2026-12-03T05:31:20.250Z");
/// # Ok::<(), pdigger_outdoors_sdk::OutdoorsError>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateTime(i64);

impl DateTime {
    /// The time this many milliseconds after 1970-01-01T00:00:00Z.
    pub fn from_ms(ms: i64) -> Self {
        Self(ms.clamp(FIRST_MS, LAST_MS))
    }

    /// Milliseconds since 1970-01-01T00:00:00Z.
    pub fn ms(self) -> i64 {
        self.0
    }

    /// The time of this computer.
    pub fn now() -> Self {
        SystemTime::now().into()
    }

    /// An ISO 8601 date and time (`Z`, an offset, or none, which is UTC), rounded to the millisecond; none when it is not
    /// one.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.trim_matches([' ', '\t', '\r', '\n']);
        let mut scan = Scan(text.as_bytes());
        let date = scan.date()?;
        scan.one_of(b"Tt ")?;
        let hour = scan.digits(2)?;
        scan.one_of(b":")?;
        let minute = scan.digits(2)?;
        let (mut second, mut ms) = (0, 0);
        if scan.one_of(b":").is_some() {
            second = scan.digits(2)?;
            if scan.one_of(b".").is_some() {
                ms = scan.fraction()?;
            }
        }
        scan.one_of(b" ");
        let mut shift = 0;
        match scan.one_of(b"Zz+-") {
            None | Some(b'Z' | b'z') => {}
            Some(sign) => {
                let hours = scan.digits(2)?;
                scan.one_of(b":");
                let minutes = scan.digits(2)?;
                if hours > 23 || minutes > 59 {
                    return None;
                }
                shift = (hours * 60 + minutes) * if sign == b'+' { -60_000 } else { 60_000 };
            }
        }
        if !scan.0.is_empty() || hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        let at_once = date + ((hour * 60 + minute) * 60 + second) * 1000 + ms;
        // Python's datetimes end with the year 9999: a time that is after it before its zone is taken off is none
        let t = (at_once <= LAST_MS).then_some(at_once + shift)?;
        (FIRST_MS..=LAST_MS).contains(&t).then_some(Self(t))
    }

    /// A date such as `2026-12-03`, its first instant.
    pub(crate) fn parse_date(text: &str) -> Option<Self> {
        let mut scan = Scan(text.as_bytes());
        let date = scan.date()?;
        scan.0.is_empty().then_some(Self(date))
    }

    /// Seconds from `start` to this time.
    pub fn seconds_since(self, start: DateTime) -> f64 {
        (self.0 - start.0) as f64 / 1000.0
    }

    /// `2026-12-03`.
    pub(crate) fn day(self) -> String {
        self.to_string()[..10].to_owned()
    }

    /// The time this many milliseconds later.
    pub(crate) fn plus_ms(self, ms: i64) -> Self {
        Self::from_ms(self.0.saturating_add(ms))
    }
}

/// `2026-12-03T05:31:20.250Z`.
impl fmt::Display for DateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (year, month, day) = civil(self.0.div_euclid(DAY_MS));
        let ms = self.0.rem_euclid(DAY_MS);
        let (s, ms) = (ms / 1000, ms % 1000);
        let (hour, minute, second) = (s / 3600, s / 60 % 60, s % 60);
        write!(f, "{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{ms:03}Z")
    }
}

impl FromStr for DateTime {
    type Err = OutdoorsError;

    fn from_str(text: &str) -> Result<Self> {
        Self::parse(text).ok_or_else(|| OutdoorsError::new(ErrorCode::InvalidParam, format!("not a time: '{text}'")))
    }
}

impl From<SystemTime> for DateTime {
    fn from(t: SystemTime) -> Self {
        let ms = |d: Duration| i64::try_from(d.as_millis()).unwrap_or(i64::MAX);
        match t.duration_since(UNIX_EPOCH) {
            Ok(after) => Self::from_ms(ms(after)),
            Err(before) => Self::from_ms(-ms(before.duration())),
        }
    }
}

impl From<DateTime> for SystemTime {
    /// # Panics
    ///
    /// When the system cannot hold the time (on Windows before 1601; with a 32-bit clock before 1901 or after 2038).
    fn from(t: DateTime) -> Self {
        let size = Duration::from_millis(t.0.unsigned_abs());
        if t.0 < 0 { UNIX_EPOCH - size } else { UNIX_EPOCH + size }
    }
}

impl Add<Duration> for DateTime {
    type Output = Self;

    fn add(self, d: Duration) -> Self {
        self.plus_ms(i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
    }
}

impl Sub<Duration> for DateTime {
    type Output = Self;

    fn sub(self, d: Duration) -> Self {
        self.plus_ms(-i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
    }
}

/// The day number (since 1970-01-01) of a date, if there is such a date.
fn day_number(year: i64, month: i64, day: i64) -> Option<i64> {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 => 28 + i64::from(leap),
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if year < 1 || !(1..=12).contains(&month) || !(1..=days).contains(&day) {
        return None;
    }
    // years that begin in March: the leap day is the last one
    let (y, m) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    Some(y * 365 + y / 4 - y / 100 + y / 400 + (m * 153 + 2) / 5 + day - 1 - 719_468)
}

/// The date of a day number.
fn civil(number: i64) -> (i64, i64, i64) {
    let n = number + 719_468;
    let era = n.div_euclid(146_097);
    let day_of_era = n.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * day_of_year + 2) / 153;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = era * 400 + year_of_era + i64::from(month <= 2);
    (year, month, day_of_year - (153 * m + 2) / 5 + 1)
}

/// Reads a text from its beginning.
struct Scan<'a>(&'a [u8]);

impl Scan<'_> {
    /// One of these characters.
    fn one_of(&mut self, chars: &[u8]) -> Option<u8> {
        let (first, rest) = self.0.split_first()?;
        chars.contains(first).then(|| {
            self.0 = rest;
            *first
        })
    }

    /// Exactly so many ASCII digits.
    fn digits(&mut self, n: usize) -> Option<i64> {
        let (digits, rest) = self.0.split_at_checked(n)?;
        digits.iter().all(u8::is_ascii_digit).then(|| {
            self.0 = rest;
            digits.iter().fold(0, |sum, d| sum * 10 + i64::from(d - b'0'))
        })
    }

    /// From `least` to `most` ASCII digits.
    fn some_digits(&mut self, least: usize, most: usize) -> Option<&str> {
        let n = self.0.iter().take(most).take_while(|d| d.is_ascii_digit()).count();
        let (digits, rest) = self.0.split_at(n);
        self.0 = rest;
        std::str::from_utf8(digits).ok().filter(|_| n >= least)
    }

    /// `2026-12-03`, as milliseconds.
    fn date(&mut self) -> Option<i64> {
        let year = self.digits(4)?;
        self.one_of(b"-")?;
        let month = self.digits(2)?;
        self.one_of(b"-")?;
        let day = self.digits(2)?;
        Some(day_number(year, month, day)? * DAY_MS)
    }

    /// 1 to 9 decimals, as milliseconds (the fourth digit rounds).
    fn fraction(&mut self) -> Option<i64> {
        let digits = self.some_digits(1, 9)?;
        let first: i64 =
            digits.chars().chain("000".chars()).take(3).fold(0, |sum, d| sum * 10 + i64::from(d as u8 - b'0'));
        Some(first + i64::from(digits.as_bytes().get(3).is_some_and(|d| *d >= b'5')))
    }

    /// A number of `least` to `most` digits, maybe with a point and up to `decimals` decimals.
    fn number(&mut self, least: usize, most: usize, decimals: usize) -> Option<f64> {
        let mut text = self.some_digits(least, most)?.to_owned();
        if self.one_of(b".").is_some() {
            text.push('.');
            text.push_str(self.some_digits(1, decimals)?);
        }
        text.parse().ok()
    }

    /// The end of `last` and of `-2h`: a number of 1 to 9 digits with up to 3 decimals, then `s`, `m`, `h` or `d`, and
    /// nothing else. In milliseconds.
    fn back(&mut self) -> Option<f64> {
        let number = self.number(1, 9, 3)?;
        let unit = match self.one_of(b"smhd")? {
            b's' => 1000.0,
            b'm' => 60_000.0,
            b'h' => 3_600_000.0,
            _ => 86_400_000.0,
        };
        self.0.is_empty().then_some(number * unit)
    }

    /// `1:02:03.5`, the hours with 1 to 4 digits, and nothing else. In milliseconds: the hours and minutes, the seconds.
    fn offset(&mut self) -> Option<i64> {
        let hours: i64 = self.some_digits(1, 4)?.parse().ok()?;
        self.one_of(b":")?;
        let minutes = self.digits(2).filter(|m| *m < 60)?;
        self.one_of(b":")?;
        let seconds = self.number(2, 2, 9).filter(|s| *s < 60.0)?;
        self.0.is_empty().then_some((hours * 60 + minutes) * 60_000 + half_up(seconds * 1000.0))
    }
}

/// A time argument: the API's own words (`"2026-12-03T05:31:20Z"`, `"2026-12-03"`, `"now"`, `"-2h"`, `"+00:10:00"`), a
/// [`DateTime`], a [`SystemTime`], or UTC epoch seconds.
///
/// ```
/// use pdigger_outdoors_sdk::{DateTime, When};
///
/// let words = When::from("-2h");
/// let time = When::from(DateTime::from_ms(0));
/// let seconds = When::from(1796275880.25);
/// assert_ne!(words, time);
/// assert_ne!(time, seconds);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub enum When {
    /// Words, which the unit checks.
    Words(String),
    /// A time.
    Time(DateTime),
    /// UTC epoch seconds.
    Seconds(f64),
}

impl When {
    /// The argument as the API takes it; an `invalid_param` error of this `field` when it is no time. Words are passed on
    /// as they are: the unit knows its streams and checks them.
    pub fn param(&self, field: &str) -> Result<String> {
        match self {
            When::Words(text) => Ok(strip(text).to_owned()),
            When::Time(t) => Ok(t.to_string()),
            When::Seconds(s) if s.abs() <= 1e11 => {
                let ms = half_up(s * 1000.0);
                if (FIRST_MS..=LAST_MS).contains(&ms) {
                    return Ok(DateTime(ms).to_string());
                }
                Err(OutdoorsError::invalid(field, format!("not a time (before year 1 or after year 9999): {s:?}")))
            }
            When::Seconds(_) => {
                let words = "not a time: epoch seconds are a number of at most 1e11 in size";
                Err(OutdoorsError::invalid(field, words))
            }
        }
    }
}

impl From<&str> for When {
    fn from(text: &str) -> Self {
        When::Words(text.to_owned())
    }
}

impl From<String> for When {
    fn from(text: String) -> Self {
        When::Words(text)
    }
}

impl From<DateTime> for When {
    fn from(t: DateTime) -> Self {
        When::Time(t)
    }
}

impl From<SystemTime> for When {
    fn from(t: SystemTime) -> Self {
        When::Time(t.into())
    }
}

impl From<f64> for When {
    fn from(seconds: f64) -> Self {
        When::Seconds(seconds)
    }
}

/// Milliseconds, halves up.
pub(crate) fn half_up(ms: f64) -> i64 {
    (ms + 0.5).floor() as i64
}

/// The `from` and `to` of a stretch of time.
pub type Window = (Option<String>, Option<String>);

/// The `from` and `to` of a stretch of time given in one of three ways: `since` and/or `until`, `last` such as `2h`, or
/// `day` such as `2026-11-06` (a whole UTC day).
pub fn window(since: Option<&When>, until: Option<&When>, last: Option<&str>, day: Option<&str>) -> Result<Window> {
    let ways = usize::from(since.or(until).is_some()) + usize::from(last.is_some()) + usize::from(day.is_some());
    if ways > 1 {
        return Err(OutdoorsError::invalid("last", "give since and until, or last, or day, not several of them"));
    }
    if let Some(last) = last {
        let text = strip(last);
        let text = text.strip_prefix('-').unwrap_or(text);
        let bad =
            || OutdoorsError::invalid("last", format!("last is a number and s, m, h or d, as in '2h', not '{last}'"));
        Scan(text.as_bytes()).back().ok_or_else(bad)?;
        return Ok((Some(format!("-{text}")), None));
    }
    if let Some(day) = day {
        let text = strip(day).to_owned();
        let bad = || OutdoorsError::invalid("day", format!("day is a date, as in '2026-11-06', not '{text}'"));
        DateTime::parse_date(&text).ok_or_else(bad)?;
        return Ok((Some(text.clone()), Some(text)));
    }
    Ok((since.map(|t| t.param("since")).transpose()?, until.map(|t| t.param("until")).transpose()?))
}

/// The instant a time parameter means, as the unit reads it: an ISO time; a date (its first instant, for the role `to` the
/// next day's); `now` and `-90s`, `-15m`, `-2h`, `-3d` from `newest`, the newest data of what is asked; `+HH:MM:SS` from
/// `start`, the stream's first data. `role` is the parameter (`from`, `to`, `at` or `since`), which errors name.
pub fn resolve(text: &str, role: &str, newest: Option<DateTime>, start: Option<DateTime>) -> Result<DateTime> {
    let text = strip(text);
    let t = match DateTime::parse(text) {
        Some(t) => Some(t.0),
        None => meant(text, role, newest, start)?,
    };
    t.filter(|t| (EARLIEST_MS..=LATEST_MS).contains(t))
        .map(DateTime)
        .ok_or_else(|| OutdoorsError::invalid(role, format!("not a time: '{text}'")))
}

/// What a date, `now`, `-15m` or `+00:10:00` means, in milliseconds.
fn meant(text: &str, role: &str, newest: Option<DateTime>, start: Option<DateTime>) -> Result<Option<i64>> {
    if let Some(date) = DateTime::parse_date(text) {
        return Ok(Some(if role == "to" { date.0 + DAY_MS } else { date.0 }));
    }
    let back = if text == "now" { Some(0.0) } else { text.strip_prefix('-').and_then(|t| Scan(t.as_bytes()).back()) };
    if let Some(back) = back {
        let newest = newest.ok_or_else(|| OutdoorsError::no_data("there is no data yet").with_field(role))?;
        return Ok(Some(newest.0 - half_up(back)));
    }
    let offset = text.strip_prefix('+').and_then(|t| Scan(t.as_bytes()).offset());
    Ok(start.and_then(|start| offset.map(|offset| start.0 + offset)))
}
