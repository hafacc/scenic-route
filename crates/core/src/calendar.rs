//! Civil dates in the city's own zone; the caller converts the instant, so the core carries no zone data.

const MILLISECONDS_PER_DAY: i64 = 86_400_000;

/// The departure as the city's wall clock reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalClock {
    /// The local calendar year.
    pub year: i32,
    /// The local month, 1 to 12.
    pub month: u32,
    /// The local day of the month, 1 to 31.
    pub day: u32,
    /// Seconds since local midnight.
    pub seconds_of_day: u32,
    /// The same instant as ms since the Unix epoch, which the sun is placed by.
    pub epoch_ms: i64,
}

impl LocalClock {
    /// The minute the departure falls in, which the sun and timetable fields are keyed on.
    pub fn tick(&self) -> i64 {
        self.epoch_ms.div_euclid(60_000)
    }

    /// The local date as days since 1970-01-01.
    pub fn epoch_day(&self) -> i64 {
        days_from_civil(self.year, self.month, self.day)
    }

    /// The local date, `offset` days on, as GTFS's YYYYMMDD number.
    pub fn shifted_day(&self, offset: i64) -> u32 {
        day_number(self.epoch_day() + offset)
    }
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
pub fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let year = i64::from(year) - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = i64::from(month);
    let day_of_year = (153 * (month + if month > 2 { -3 } else { 9 }) + 2) / 5 + i64::from(day) - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// The date of a day count since 1970-01-01, as (year, month, day).
pub fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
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
    (year as i32, month as u32, day as u32)
}

/// A day count since 1970-01-01 as YYYYMMDD.
pub fn day_number(days: i64) -> u32 {
    let (year, month, day) = civil_from_days(days);
    (year as u32) * 10_000 + month * 100 + day
}

/// A YYYYMMDD number as days since 1970-01-01.
pub fn days_of_number(day: u32) -> i64 {
    days_from_civil((day / 10_000) as i32, (day / 100) % 100, day % 100)
}

/// Monday 0 through Sunday 6, the bit a GTFS service mask uses.
pub fn weekday_bit(day: u32) -> u32 {
    // 1970-01-01 was a Thursday, bit 3.
    (days_of_number(day) + 3).rem_euclid(7) as u32
}

/// Midnight UTC of a day count, in milliseconds, as `Date.UTC` gives it.
pub fn utc_ms(days: i64) -> f64 {
    (days * MILLISECONDS_PER_DAY) as f64
}

/// Days since 1970-01-01 of an ISO "YYYY-MM-DD", or None if it is not one.
pub fn parse_iso_day(text: &str) -> Option<i64> {
    let mut parts = text.splitn(3, '-');
    let year = parts.next()?.parse().ok()?;
    let month = parts.next()?.parse().ok()?;
    let day = parts.next()?.parse().ok()?;
    if (1..=12).contains(&month) && (1..=31).contains(&day) {
        Some(days_from_civil(year, month, day))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_round_trip() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 3, 1), 11_017);
        for days in [-1000, 0, 11_017, 20_000, 21_000] {
            let (year, month, day) = civil_from_days(days);
            assert_eq!(days_from_civil(year, month, day), days);
        }
    }

    #[test]
    fn weekdays() {
        // 2027-04-21 is a Wednesday.
        assert_eq!(weekday_bit(20_270_421), 2);
        assert_eq!(weekday_bit(19_700_101), 3);
    }

    #[test]
    fn shifts_across_months() {
        let clock = LocalClock {
            year: 2027,
            month: 3,
            day: 1,
            seconds_of_day: 0,
            epoch_ms: 0,
        };
        assert_eq!(clock.shifted_day(-1), 20_270_228);
        assert_eq!(clock.shifted_day(0), 20_270_301);
    }
}
