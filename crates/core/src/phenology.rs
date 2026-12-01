//! How much light and rain a crown keeps off by date; a port of web/src/shade/phenology.ts.

use crate::calendar::{LocalClock, days_from_civil, utc_ms};

/// Rain kept off the sidewalk by a crown in leaf (Zabret & Sraj's urban birch).
pub const RAIN_IN_LEAF: f64 = 0.35;
const RAIN_LEAF_OFF: f64 = 0.15;

// [month, day]: leaf-out late April, peak fall late October to mid November (NYC Parks).
const LEAF_OUT: [(u32, u32); 2] = [(4, 12), (5, 6)];
const LEAF_FALL: [(u32, u32); 2] = [(10, 5), (12, 5)];

// A smoothstep over the transition, in milliseconds as the TS reads Date.UTC.
fn ramp(day_ms: f64, year: i32, [start, end]: [(u32, u32); 2]) -> f64 {
    let from = utc_ms(days_from_civil(year, start.0, start.1));
    let to = utc_ms(days_from_civil(year, end.0, end.1));
    let fraction = ((day_ms - from) / (to - from)).clamp(0.0, 1.0);
    fraction * fraction * (3.0 - 2.0 * fraction)
}

// 0 in winter, 1 in summer; a city whose trees keep their leaves has no winter.
fn leaf_on(clock: &LocalClock, evergreen: bool) -> f64 {
    if evergreen {
        1.0
    } else {
        let day_ms = utc_ms(clock.epoch_day());
        ramp(day_ms, clock.year, LEAF_OUT) - ramp(day_ms, clock.year, LEAF_FALL)
    }
}

// i-Tree shade coefficients in leaf; Heisler's leafless ratio times that bare.
const LIGHT_IN_LEAF: f64 = 0.814;
const LIGHT_LEAF_OFF: f64 = 0.4;

/// The share of direct sunlight a crown blocks on the departure's local day.
pub fn canopy_tau(clock: &LocalClock, evergreen: bool) -> f64 {
    LIGHT_LEAF_OFF + (LIGHT_IN_LEAF - LIGHT_LEAF_OFF) * leaf_on(clock, evergreen)
}

/// The share of rain a crown directly overhead keeps off on the departure's local day.
pub fn rain_tau(clock: &LocalClock, evergreen: bool) -> f64 {
    RAIN_LEAF_OFF + (RAIN_IN_LEAF - RAIN_LEAF_OFF) * leaf_on(clock, evergreen)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(month: u32, day: u32) -> LocalClock {
        LocalClock {
            year: 2027,
            month,
            day,
            seconds_of_day: 0,
            epoch_ms: 0,
        }
    }

    #[test]
    fn leaf_off_in_winter_and_in_leaf_in_summer() {
        assert_eq!(rain_tau(&on(1, 15), false), RAIN_LEAF_OFF);
        assert_eq!(rain_tau(&on(7, 15), false), RAIN_IN_LEAF);
        assert_eq!(rain_tau(&on(1, 15), true), RAIN_IN_LEAF);
        let spring = rain_tau(&on(4, 21), false);
        assert!(spring > RAIN_LEAF_OFF && spring < RAIN_IN_LEAF);
    }
}
