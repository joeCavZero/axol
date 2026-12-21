//! The `time` module: the clock and UTC dates.
//!
//! Times are `int` milliseconds since the Unix epoch (1970-01-01T00:00:00Z),
//! negative before it. Every date is in **UTC**: the Rust std has no time
//! zone database, so there are no local times.
//!
//! Dates convert with Howard Hinnant's `days_from_civil` and
//! `civil_from_days`, which use the proleptic Gregorian calendar and work
//! for any year, before 1970 included.
//!
//! Sleeping is `threads:sleep(ms)`, which lets the other threads run.

use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use fire::prelude::*;

use crate::standard::utils::*;

const MS_PER_DAY: i64 = 86_400_000;

const DATE_FIELDS: [&str; 9] = [
    "year",
    "month",
    "day",
    "hour",
    "minute",
    "second",
    "millisecond",
    "weekday",
    "yearday",
];

pub fn setup(fire: &mut FireEnv) -> Result<FireUnit, FireError> {
    let mut module = FireUnit::library();

    let date_type = new_type(fire, &mut module, "Date", &DATE_FIELDS);

    let functions: [(&str, AxolNativeFunction); 6] = [
        ("now_ms", now_ms),
        ("monotonic_ns", monotonic_ns),
        ("from_date", from_date),
        ("format", format),
        ("iso", iso),
        ("parse_iso", parse_iso),
    ];

    match register_functions(fire, &mut module, &functions) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    match module.register_immutable_native_function(fire, "date", move |ctx| date(ctx, date_type)) {
        Ok(()) => Ok(module),
        Err(e) => Err(e),
    }
}

// ======================
// Calendar
// ======================

/// Days since 1970-01-01 of a proleptic Gregorian date (Hinnant).
pub fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let year_of_era = year - era * 400;
    let month_index = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;

    era * 146_097 + day_of_era - 719_468
}

/// The `(year, month, day)` of a day count since 1970-01-01 (Hinnant).
pub fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_index + 2) / 5 + 1;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);

    (year, month, day)
}

fn is_leap_year(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: i64) -> i64 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// A UTC date and time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AxolDate {
    pub year: i64,
    pub month: i64,
    pub day: i64,
    pub hour: i64,
    pub minute: i64,
    pub second: i64,
    pub millisecond: i64,
}

impl AxolDate {
    pub fn from_ms(ms: i64) -> Self {
        let days = ms.div_euclid(MS_PER_DAY);
        let rest = ms.rem_euclid(MS_PER_DAY);
        let (year, month, day) = civil_from_days(days);

        Self {
            year,
            month,
            day,
            hour: rest / 3_600_000,
            minute: rest / 60_000 % 60,
            second: rest / 1000 % 60,
            millisecond: rest % 1000,
        }
    }

    /// Milliseconds since the epoch, or `None` when it does not fit.
    pub fn to_ms(self) -> Option<i64> {
        let days = days_from_civil(self.year, self.month, self.day);
        let time = ((self.hour * 60 + self.minute) * 60 + self.second) * 1000 + self.millisecond;

        days.checked_mul(MS_PER_DAY)
            .and_then(|ms| ms.checked_add(time))
    }

    /// ISO weekday: 1 is Monday, 7 is Sunday.
    pub fn weekday(self) -> i64 {
        // 1970-01-01 was a Thursday (4).
        (days_from_civil(self.year, self.month, self.day) + 3).rem_euclid(7) + 1
    }

    /// Day of the year, 1 to 366.
    pub fn yearday(self) -> i64 {
        days_from_civil(self.year, self.month, self.day) - days_from_civil(self.year, 1, 1) + 1
    }

    /// The first field that is out of range, with its valid range.
    pub fn invalid_field(self) -> Option<String> {
        if !(1..=12).contains(&self.month) {
            return Some(format!("month {} is not in 1..12", self.month));
        }

        let max_day = days_in_month(self.year, self.month);

        if !(1..=max_day).contains(&self.day) {
            return Some(format!(
                "day {} is not in 1..{max_day} for {}-{:02}",
                self.day, self.year, self.month
            ));
        }

        let ranges = [
            ("hour", self.hour, 23),
            ("minute", self.minute, 59),
            ("second", self.second, 59),
            ("millisecond", self.millisecond, 999),
        ];

        for (name, value, max) in ranges {
            if !(0..=max).contains(&value) {
                return Some(format!("{name} {value} is not in 0..{max}"));
            }
        }

        // Keeps the day arithmetic far from overflowing.
        if self.year.abs() > 100_000_000 {
            return Some(format!("year {} is out of range", self.year));
        }

        None
    }

    /// Formats with `%Y %m %d %H %M %S %L %u %j %%`.
    pub fn format(self, pattern: &str) -> Result<String, String> {
        let mut out = String::new();
        let mut chars = pattern.chars();

        while let Some(c) = chars.next() {
            if c != '%' {
                out.push(c);
                continue;
            }

            match chars.next() {
                Some('Y') => {
                    if self.year < 0 {
                        out.push_str(&format!("-{:04}", -self.year));
                    } else {
                        out.push_str(&format!("{:04}", self.year));
                    }
                }

                Some('m') => out.push_str(&format!("{:02}", self.month)),
                Some('d') => out.push_str(&format!("{:02}", self.day)),
                Some('H') => out.push_str(&format!("{:02}", self.hour)),
                Some('M') => out.push_str(&format!("{:02}", self.minute)),
                Some('S') => out.push_str(&format!("{:02}", self.second)),
                Some('L') => out.push_str(&format!("{:03}", self.millisecond)),
                Some('u') => out.push_str(&self.weekday().to_string()),
                Some('j') => out.push_str(&format!("{:03}", self.yearday())),
                Some('%') => out.push('%'),

                Some(other) => {
                    return Err(format!(
                        "unknown directive '%{other}' (valid: %Y %m %d %H %M %S %L %u %j %%)"
                    ));
                }

                None => return Err("the pattern ends with a lone '%'".to_string()),
            }
        }

        Ok(out)
    }

    /// Parses exactly `YYYY-MM-DDTHH:MM:SS[.mmm]Z`.
    pub fn parse_iso(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();

        let digits = |range: std::ops::Range<usize>| -> Option<i64> {
            let part = bytes.get(range)?;

            if part.iter().all(u8::is_ascii_digit) {
                std::str::from_utf8(part).ok()?.parse().ok()
            } else {
                None
            }
        };

        let separators = [(4, b'-'), (7, b'-'), (10, b'T'), (13, b':'), (16, b':')];

        for (index, separator) in separators {
            if bytes.get(index) != Some(&separator) {
                return None;
            }
        }

        let millisecond = match bytes.len() {
            20 if bytes[19] == b'Z' => 0,
            24 if bytes[19] == b'.' && bytes[23] == b'Z' => digits(20..23)?,
            _ => return None,
        };

        let date = Self {
            year: digits(0..4)?,
            month: digits(5..7)?,
            day: digits(8..10)?,
            hour: digits(11..13)?,
            minute: digits(14..16)?,
            second: digits(17..19)?,
            millisecond,
        };

        match date.invalid_field() {
            Some(_) => None,
            None => Some(date),
        }
    }
}

// ======================
// Functions
// ======================

/// `time:now_ms()`: milliseconds since the Unix epoch, negative if the
/// system clock is set before 1970.
fn now_ms(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_no_args(ctx, "time:now_ms") {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let ms = match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(elapsed) => elapsed.as_millis() as i64,
        Err(e) => -(e.duration().as_millis() as i64),
    };

    Ok(int_cell(ms as isize))
}

static MONOTONIC_START: OnceLock<Instant> = OnceLock::new();

/// `time:monotonic_ns()`: nanoseconds since a fixed instant (the first
/// call). It never goes back, so it measures intervals; it says nothing
/// about the date.
fn monotonic_ns(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    match expect_no_args(ctx, "time:monotonic_ns") {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let start = MONOTONIC_START.get_or_init(Instant::now);
    let elapsed = start.elapsed().as_nanos();

    Ok(int_cell(isize::try_from(elapsed).unwrap_or(isize::MAX)))
}

fn arg_ms(ctx: &FireNativeFunctionCallContext, name: &str, index: usize) -> Result<i64, FireError> {
    match arg_int(ctx, name, index) {
        Ok(ms) => Ok(ms as i64),
        Err(e) => Err(e),
    }
}

/// `time:date(ms)`: the `time:Date` of `ms`, in UTC.
fn date(
    ctx: &mut FireNativeFunctionCallContext,
    date_type: FireHeapPtr,
) -> Result<FireBindedCell, FireError> {
    let name = "time:date";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let ms = match arg_ms(ctx, name, 0) {
        Ok(ms) => ms,
        Err(e) => return Err(e),
    };

    let date = AxolDate::from_ms(ms);

    let values = [
        date.year,
        date.month,
        date.day,
        date.hour,
        date.minute,
        date.second,
        date.millisecond,
        date.weekday(),
        date.yearday(),
    ];

    let fields = DATE_FIELDS
        .iter()
        .zip(values)
        .map(|(field, value)| (*field, int_cell(value as isize)))
        .collect();

    new_typed_object(ctx, date_type, fields)
}

/// `time:from_date(d)`: the milliseconds of a date. `d` is a `time:Date`
/// or any object with the same date fields (`weekday` and `yearday` are
/// ignored). Every field is checked: February 31st is an error.
fn from_date(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "time:from_date";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let date_cell = arg(ctx, 0);
    let mut values = [0i64; 7];

    for (index, field) in DATE_FIELDS.iter().take(7).enumerate() {
        match object_field(ctx, &date_cell, field) {
            Some(FireCell::Int(value)) => values[index] = value as i64,

            Some(other) => {
                return Err(fail(format!(
                    "{name}() expected field '{field}' to be an int, got {}",
                    kind_name(ctx, &other)
                )));
            }

            None => {
                return Err(fail(format!(
                    "{name}() expected a time:Date (an object with year, month, day, hour, minute, second and millisecond), missing '{field}'"
                )));
            }
        }
    }

    let date = AxolDate {
        year: values[0],
        month: values[1],
        day: values[2],
        hour: values[3],
        minute: values[4],
        second: values[5],
        millisecond: values[6],
    };

    if let Some(problem) = date.invalid_field() {
        return Err(fail(format!("{name}() got an invalid date: {problem}")));
    }

    match date.to_ms().and_then(|ms| isize::try_from(ms).ok()) {
        Some(ms) => Ok(int_cell(ms)),
        None => Err(fail(format!("{name}() date is out of range"))),
    }
}

/// `time:format(ms, pattern)`: `ms` formatted in UTC.
fn format(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "time:format";

    match expect_args(ctx, name, 2) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let ms = match arg_ms(ctx, name, 0) {
        Ok(ms) => ms,
        Err(e) => return Err(e),
    };

    let pattern = match arg_string(ctx, name, 1) {
        Ok(pattern) => pattern,
        Err(e) => return Err(e),
    };

    match AxolDate::from_ms(ms).format(&pattern) {
        Ok(text) => Ok(string_cell(ctx, text)),
        Err(problem) => Err(fail(format!("{name}() {problem}"))),
    }
}

/// `time:iso(ms)`: `"2026-12-21T13:13:26.000Z"`.
fn iso(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "time:iso";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let ms = match arg_ms(ctx, name, 0) {
        Ok(ms) => ms,
        Err(e) => return Err(e),
    };

    match AxolDate::from_ms(ms).format("%Y-%m-%dT%H:%M:%S.%LZ") {
        Ok(text) => Ok(string_cell(ctx, text)),
        Err(problem) => Err(fail(format!("{name}() {problem}"))),
    }
}

/// `time:parse_iso(s)`: the milliseconds of `YYYY-MM-DDTHH:MM:SS[.mmm]Z`,
/// or `nil` if `s` is not exactly that or not a valid date.
fn parse_iso(ctx: &mut FireNativeFunctionCallContext) -> Result<FireBindedCell, FireError> {
    let name = "time:parse_iso";

    match expect_args(ctx, name, 1) {
        Ok(()) => {}
        Err(e) => return Err(e),
    }

    let text = match arg_string(ctx, name, 0) {
        Ok(text) => text,
        Err(e) => return Err(e),
    };

    match AxolDate::parse_iso(&text).and_then(AxolDate::to_ms) {
        Some(ms) => Ok(int_cell(ms as isize)),
        None => nil(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_from_days_known_dates() {
        assert_eq!(civil_from_days(0), (1970, 1, 1));
        assert_eq!(civil_from_days(-1), (1969, 12, 31));
        assert_eq!(civil_from_days(10_957), (2000, 1, 1));
        assert_eq!(civil_from_days(11_016), (2000, 2, 29));
        assert_eq!(civil_from_days(-25_508), (1900, 3, 1));
        assert_eq!(civil_from_days(-719_468), (0, 3, 1));
        assert_eq!(civil_from_days(20_808), (2026, 12, 21));
    }

    #[test]
    fn days_round_trip() {
        for days in (-1_000_000..1_000_000).step_by(997) {
            let (y, m, d) = civil_from_days(days);
            assert_eq!(days_from_civil(y, m, d), days);
        }
    }

    #[test]
    fn weekdays_and_yeardays() {
        let epoch = AxolDate::from_ms(0);
        assert_eq!(epoch.weekday(), 4);
        assert_eq!(epoch.yearday(), 1);

        let date = AxolDate::from_ms(days_from_civil(2024, 12, 31) * MS_PER_DAY);
        assert_eq!(date.yearday(), 366);
        assert_eq!(date.weekday(), 2);
    }

    #[test]
    fn leap_years() {
        assert!(is_leap_year(2000));
        assert!(is_leap_year(2024));
        assert!(!is_leap_year(1900));
        assert!(!is_leap_year(2023));
    }

    #[test]
    fn iso_round_trip() {
        let date = AxolDate::parse_iso("2026-12-21T13:13:26.042Z").unwrap();
        assert_eq!(
            date.format("%Y-%m-%dT%H:%M:%S.%LZ").unwrap(),
            "2026-12-21T13:13:26.042Z"
        );

        assert!(AxolDate::parse_iso("2026-02-30T00:00:00Z").is_none());
        assert!(AxolDate::parse_iso("2026-12-21 13:13:26Z").is_none());
        assert!(AxolDate::parse_iso("2026-12-21T13:13:26").is_none());
    }
}
