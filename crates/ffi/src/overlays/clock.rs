//! A region's wall clock at an instant, which the overlays' day is read from.

use jiff::Timestamp;
use jiff::tz::TimeZone;
use scenic_core::LocalClock;

/// The instant `epoch_ms` on the wall clock of `time_zone` (an IANA name such as
/// `America/New_York`); an empty or unknown name reads as UTC.
pub(crate) fn local_clock(time_zone: &str, epoch_ms: i64) -> LocalClock {
    let zone = jiff::tz::db().get(time_zone).unwrap_or(TimeZone::UTC);
    let instant = Timestamp::from_millisecond(epoch_ms).unwrap_or(Timestamp::UNIX_EPOCH);
    let civil = zone.to_datetime(instant);
    LocalClock {
        year: i32::from(civil.year()),
        month: u32::from(civil.month().unsigned_abs()),
        day: u32::from(civil.day().unsigned_abs()),
        seconds_of_day: u32::from(civil.hour().unsigned_abs()) * 3600
            + u32::from(civil.minute().unsigned_abs()) * 60
            + u32::from(civil.second().unsigned_abs()),
        epoch_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_day_is_the_regions_own() {
        // 2026-03-22 03:00 UTC is still the 21st in New York and San Francisco.
        let instant = 1_774_148_400_000;
        let new_york = local_clock("America/New_York", instant);
        assert_eq!((new_york.year, new_york.month, new_york.day), (2026, 3, 21));
        assert_eq!(new_york.seconds_of_day, 23 * 3600);
        let utc = local_clock("", instant);
        assert_eq!((utc.month, utc.day, utc.seconds_of_day), (3, 22, 3 * 3600));
        assert_eq!(local_clock("Nowhere/Nothing", instant), utc);
    }
}
