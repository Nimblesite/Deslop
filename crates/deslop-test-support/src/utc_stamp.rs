//! RFC 3339 UTC timestamps to the second, for report names and manifests.
//! Written here so the workspace carries no date crate for two call sites.

use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds in a minute.
const SECONDS_PER_MINUTE: u64 = 60;
/// Seconds in an hour.
const SECONDS_PER_HOUR: u64 = 3_600;
/// Seconds in a day.
const SECONDS_PER_DAY: u64 = 86_400;
/// Days from 0000-03-01 to 1970-01-01 in the proleptic Gregorian calendar.
const EPOCH_SHIFT_DAYS: u64 = 719_468;
/// Days in one 400-year Gregorian cycle.
const DAYS_PER_ERA: u64 = 146_097;
/// The index of the last day of a cycle, its one leap day past the centuries.
const LAST_DAY_OF_ERA: u64 = 146_096;
/// Years in one Gregorian cycle.
const YEARS_PER_ERA: u64 = 400;
/// Days in a year that starts on 1 March, and in its 4- and 100-year groups.
const DAYS_PER_YEAR: u64 = 365;
/// Days in four March-based years, less the leap day.
const DAYS_PER_FOUR_YEARS: u64 = 1_460;
/// Days in a March-based century.
const DAYS_PER_CENTURY: u64 = 36_524;
/// March-based month arithmetic: five months hold 153 days.
const DAYS_PER_FIVE_MONTHS: u64 = 153;
/// A leap year comes every fourth year, except most century years.
const YEARS_PER_LEAP: u64 = 4;
/// Years in a century.
const YEARS_PER_CENTURY: u64 = 100;
/// Months in the 153-day group.
const MONTHS_IN_GROUP: u64 = 5;
/// The calendar number of March, the first March-based month.
const MARCH: u64 = 3;
/// Calendar months before March.
const MONTHS_BEFORE_MARCH: u64 = 2;
/// Months in a year.
const MONTHS_PER_YEAR: u64 = 12;
/// First March-based month index that falls in the next calendar year.
const JANUARY_INDEX: u64 = 10;

/// `moment` as `YYYY-MM-DDTHH:MM:SSZ`. A moment before 1970 reads as the epoch.
#[must_use]
pub fn rfc3339_utc_seconds(moment: SystemTime) -> String {
    let seconds = moment
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let (year, month, day) = civil_date(seconds / SECONDS_PER_DAY);
    let in_day = seconds % SECONDS_PER_DAY;
    let hour = in_day / SECONDS_PER_HOUR;
    let minute = in_day % SECONDS_PER_HOUR / SECONDS_PER_MINUTE;
    let second = in_day % SECONDS_PER_MINUTE;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}

/// The Gregorian `(year, month, day)` of a day count since 1970-01-01.
fn civil_date(days_since_epoch: u64) -> (u64, u64, u64) {
    let shifted = days_since_epoch.saturating_add(EPOCH_SHIFT_DAYS);
    let day_of_era = shifted % DAYS_PER_ERA;
    let leap_drift = (day_of_era / DAYS_PER_FOUR_YEARS)
        .saturating_add(day_of_era / LAST_DAY_OF_ERA)
        .saturating_sub(day_of_era / DAYS_PER_CENTURY);
    let year_of_era = day_of_era.saturating_sub(leap_drift) / DAYS_PER_YEAR;
    let (month, day) = month_and_day(day_of_era.saturating_sub(year_start(year_of_era)));
    let carry = u64::from(month < MARCH);
    let year = year_of_era
        .saturating_add((shifted / DAYS_PER_ERA).saturating_mul(YEARS_PER_ERA))
        .saturating_add(carry);
    (year, month, day)
}

/// The day of the era on which March-based year `year_of_era` starts.
fn year_start(year_of_era: u64) -> u64 {
    DAYS_PER_YEAR
        .saturating_mul(year_of_era)
        .saturating_add(year_of_era / YEARS_PER_LEAP)
        .saturating_sub(year_of_era / YEARS_PER_CENTURY)
}

/// The calendar `(month, day)` of a day counted from 1 March.
fn month_and_day(day_of_year: u64) -> (u64, u64) {
    let month_index = MONTHS_IN_GROUP
        .saturating_mul(day_of_year)
        .saturating_add(MONTHS_BEFORE_MARCH)
        / DAYS_PER_FIVE_MONTHS;
    let month_start = DAYS_PER_FIVE_MONTHS
        .saturating_mul(month_index)
        .saturating_add(MONTHS_BEFORE_MARCH)
        / MONTHS_IN_GROUP;
    let day = day_of_year.saturating_sub(month_start).saturating_add(1);
    let month = month_index.saturating_add(MARCH);
    if month_index < JANUARY_INDEX {
        (month, day)
    } else {
        (month.saturating_sub(MONTHS_PER_YEAR), day)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// Known instants: the epoch, a leap day, a century leap day, year ends,
    /// and the last second before a month turns.
    const KNOWN: [(u64, &str); 8] = [
        (0, "1970-01-01T00:00:00Z"),
        (86_399, "1970-01-01T23:59:59Z"),
        (951_782_400, "2000-02-29T00:00:00Z"),
        (1_709_164_800, "2024-02-29T00:00:00Z"),
        (1_709_251_199, "2024-02-29T23:59:59Z"),
        (1_735_689_599, "2024-12-31T23:59:59Z"),
        (1_735_689_600, "2025-01-01T00:00:00Z"),
        (4_107_542_400, "2100-03-01T00:00:00Z"),
    ];

    #[test]
    fn known_instants_format_to_the_second() {
        for (seconds, expected) in KNOWN {
            let moment = UNIX_EPOCH + Duration::from_secs(seconds);
            assert_eq!(rfc3339_utc_seconds(moment), expected, "at {seconds}s");
        }
    }

    #[test]
    fn a_moment_before_the_epoch_reads_as_the_epoch() {
        let before = UNIX_EPOCH - Duration::from_secs(1);
        assert_eq!(rfc3339_utc_seconds(before), "1970-01-01T00:00:00Z");
    }
}
