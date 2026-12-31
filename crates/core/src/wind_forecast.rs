//! The hourly wind forecast the map's pollen tail leans on: the fixed points it is read for and the
//! National Weather Service grid it comes in. A port of web/src/pollen/wind.ts less the HTTP, which
//! the apps do.

use std::collections::HashMap;

use serde_json::Value;

use crate::error::DecodeError;
use crate::pollen_wind::{Wind, tail_weight};

const HOUR_MS: i64 = 60 * 60 * 1000;
// The forecast reaches about a week; a date past that is answered with no wind, not a guess.
const HORIZON_MS: i64 = 7 * 24 * HOUR_MS;
const KMH_PER_MS: f64 = 3.6;
const MPH_PER_MS: f64 = 2.23694;
const COMPASS: [&str; 8] = [
    "north",
    "northeast",
    "east",
    "southeast",
    "south",
    "southwest",
    "west",
    "northwest",
];

/// A fixed place the forecast is read for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindPoint {
    /// The point's id, such as `nyc-manhattan`.
    pub id: &'static str,
    /// The region whose points are read with this one.
    pub city: &'static str,
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lng: f64,
}

const fn point(id: &'static str, city: &'static str, lat: f64, lng: f64) -> WindPoint {
    WindPoint { id, city, lat, lng }
}

/// The forecast points, spread over each region where shore, river and hills turn the wind.
pub const WIND_POINTS: [WindPoint; 20] = [
    point("nyc-manhattan", "nyc", 40.7306, -73.9866),
    point("nyc-bronx", "nyc", 40.85, -73.89),
    point("nyc-queens", "nyc", 40.73, -73.82),
    point("nyc-brooklyn", "nyc", 40.65, -73.95),
    point("nyc-staten-island", "nyc", 40.58, -74.15),
    point("stl-downtown", "stl", 38.627, -90.1994),
    point("stl-forest-park", "stl", 38.637, -90.285),
    point("stl-county", "stl", 38.64, -90.4),
    point("stl-north", "stl", 38.73, -90.27),
    point("stl-east", "stl", 38.62, -90.1),
    point("sf-ocean", "sf", 37.76, -122.48),
    point("sf-downtown", "sf", 37.785, -122.405),
    point("sf-oakland", "sf", 37.8044, -122.2712),
    point("sf-berkeley", "sf", 37.87, -122.27),
    point("sf-san-leandro", "sf", 37.72, -122.16),
    point("phl-center", "phl", 39.9526, -75.1652),
    point("phl-west", "phl", 39.96, -75.22),
    point("phl-northwest", "phl", 40.06, -75.21),
    point("phl-northeast", "phl", 40.06, -75.04),
    point("phl-south", "phl", 39.91, -75.15),
];

/// The forecast point nearest a place, by distance on the ground.
pub fn nearest_point(lat: f64, lng: f64) -> &'static WindPoint {
    let mut best = &WIND_POINTS[0];
    let mut best_distance = f64::INFINITY;
    for point in &WIND_POINTS {
        let north = point.lat - lat;
        let east = (point.lng - lng) * libm::cos(lat.to_radians());
        let distance = north * north + east * east;
        if distance < best_distance {
            best = point;
            best_distance = distance;
        }
    }
    best
}

/// Hourly wind from `start_ms`, one entry per hour; NaN where the forecast says nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct WindForecast {
    /// The first hour's start, ms since the epoch.
    pub start_ms: i64,
    /// Per hour, the compass bearing the wind blows from in degrees.
    pub from_deg: Vec<f64>,
    /// Per hour, the speed in m/s.
    pub speed: Vec<f64>,
}

// An ISO 8601 date-time with a zone ("2027-05-05T12:00:00+00:00", "...Z") as ms since the epoch.
fn parse_instant(text: &str) -> Option<i64> {
    let (date, time) = text.split_once('T')?;
    let days = crate::calendar::parse_iso_day(date)?;
    let (clock, offset_minutes) = if let Some(clock) = time.strip_suffix('Z') {
        (clock, 0)
    } else {
        let split = time.rfind(['+', '-'])?;
        let (clock, zone) = time.split_at(split);
        let sign = if zone.starts_with('-') { -1 } else { 1 };
        let (hours, minutes) = zone[1..].split_once(':')?;
        let minutes = hours.parse::<i64>().ok()? * 60 + minutes.parse::<i64>().ok()?;
        (clock, sign * minutes)
    };
    let mut fields = clock.splitn(3, ':');
    let hour: i64 = fields.next()?.parse().ok()?;
    let minute: i64 = fields.next()?.parse().ok()?;
    let second: f64 = fields
        .next()
        .map_or(Some(0.0), |field| field.parse().ok())?;
    if !(0..24).contains(&hour) || !(0..60).contains(&minute) || !(0.0..61.0).contains(&second) {
        return None;
    }
    Some(
        (days * 86_400 + hour * 3600 + minute * 60 - offset_minutes * 60) * 1000
            + (second * 1000.0).floor() as i64,
    )
}

// "P1DT6H" and the like as days, hours and minutes; None for anything else.
fn parse_duration(text: &str) -> Option<(i64, i64, i64)> {
    let rest = text.strip_prefix('P')?;
    let (date_part, time_part) = match rest.split_once('T') {
        Some((date_part, time_part)) => (date_part, Some(time_part)),
        None => (rest, None),
    };
    let number = |digits: &str| -> Option<i64> {
        (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| digits.parse().ok())
            .flatten()
    };
    let days = match date_part.strip_suffix('D') {
        Some(digits) => number(digits)?,
        None if date_part.is_empty() => 0,
        None => return None,
    };
    let (mut hours, mut minutes) = (0, 0);
    if let Some(mut time_part) = time_part {
        if let Some((digits, after)) = time_part.split_once('H') {
            hours = number(digits)?;
            time_part = after;
        }
        if let Some(digits) = time_part.strip_suffix('M') {
            minutes = number(digits)?;
        } else if !time_part.is_empty() {
            return None;
        }
    }
    Some((days, hours, minutes))
}

/// An ISO 8601 `validTime`, "start/duration", as its start (ms) and whole hours; None if unreadable.
pub fn expand_valid_time(valid_time: &str) -> Option<(i64, i64)> {
    let (start, duration) = valid_time.split_once('/').unwrap_or((valid_time, ""));
    let start_ms = parse_instant(start)?;
    let (days, hours, minutes) = parse_duration(duration)?;
    let total = days * 24 + hours + (minutes + 59) / 60;
    (total > 0).then_some((start_ms, total))
}

fn hourly(layer: Option<&Value>) -> HashMap<i64, f64> {
    let mut by_hour = HashMap::new();
    let values = layer
        .and_then(|layer| layer.get("values"))
        .and_then(Value::as_array);
    for entry in values.into_iter().flatten() {
        let span = entry
            .get("validTime")
            .and_then(Value::as_str)
            .and_then(expand_valid_time);
        let value = entry.get("value").and_then(Value::as_f64);
        let (Some((start_ms, hours)), Some(value)) = (span, value) else {
            continue;
        };
        let first = start_ms.div_euclid(HOUR_MS);
        for hour in 0..hours {
            by_hour.insert(first + hour, value);
        }
    }
    by_hour
}

impl WindForecast {
    /// The grid forecast's wind layers (`properties.windDirection` and `windSpeed`) as hourly
    /// arrays; None when it carries no wind, an error when the bytes are not JSON.
    pub fn parse_grid(json: &[u8]) -> Result<Option<Self>, DecodeError> {
        let grid: Value = serde_json::from_slice(json)
            .map_err(|error| DecodeError::Invalid(format!("a wind grid: {error}")))?;
        let properties = grid.get("properties");
        let direction = hourly(properties.and_then(|found| found.get("windDirection")));
        let speed_layer = properties.and_then(|found| found.get("windSpeed"));
        let speed = hourly(speed_layer);
        // The grid reports km/h; anything else is taken to be m/s already.
        let in_kmh = speed_layer
            .and_then(|layer| layer.get("uom"))
            .and_then(Value::as_str)
            .is_some_and(|unit| unit.ends_with("km_h-1"));
        let per_ms = if in_kmh { 1.0 / KMH_PER_MS } else { 1.0 };
        let hours: Vec<i64> = direction
            .keys()
            .copied()
            .filter(|hour| speed.contains_key(hour))
            .collect();
        let (Some(&first), Some(&last)) = (hours.iter().min(), hours.iter().max()) else {
            return Ok(None);
        };
        let span = first..=last;
        Ok(Some(Self {
            start_ms: first * HOUR_MS,
            from_deg: span
                .clone()
                .map(|hour| direction.get(&hour).copied().unwrap_or(f64::NAN))
                .collect(),
            speed: span
                .map(|hour| speed.get(&hour).map_or(f64::NAN, |speed| speed * per_ms))
                .collect(),
        }))
    }

    /// The wind at `time_ms`; None outside the forecast or more than a week past `now_ms`.
    pub fn wind_at(&self, time_ms: i64, now_ms: i64) -> Option<Wind> {
        if time_ms - now_ms > HORIZON_MS {
            return None;
        }
        let hour = usize::try_from((time_ms - self.start_ms).div_euclid(HOUR_MS)).ok()?;
        let from_deg = *self.from_deg.get(hour)?;
        let speed = *self.speed.get(hour)?;
        (!from_deg.is_nan() && !speed.is_nan()).then_some(Wind { from_deg, speed })
    }
}

/// The legend's line for a wind, in the reader's words.
pub fn wind_line(wind: Option<Wind>) -> String {
    match wind {
        None => "No wind forecast for this time".to_owned(),
        Some(wind) if tail_weight(wind.speed) == 0.0 => {
            "Calm air: pollen stays near its trees".to_owned()
        }
        Some(wind) => {
            let sector = ((wind.from_deg.rem_euclid(360.0) / 45.0).round() as usize) % 8;
            let mph = (wind.speed * MPH_PER_MS).round();
            format!("Wind from the {}, {mph} mph", COMPASS[sector])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::calendar::days_from_civil;

    fn utc(year: i32, month: u32, day: u32, hour: i64) -> i64 {
        days_from_civil(year, month, day) * 86_400_000 + hour * HOUR_MS
    }

    const GRID: &str = r#"{"properties": {
        "windDirection": {"uom": "wmoUnit:degree_(angle)", "values": [
            {"validTime": "2027-05-05T12:00:00+00:00/PT2H", "value": 270},
            {"validTime": "2027-05-05T14:00:00+00:00/PT1H", "value": 0}]},
        "windSpeed": {"uom": "wmoUnit:km_h-1", "values": [
            {"validTime": "2027-05-05T12:00:00+00:00/PT3H", "value": 18}]}}}"#;

    #[test]
    fn a_valid_times_duration_expands_into_whole_hours() {
        let start = utc(2027, 5, 5, 12);
        assert_eq!(
            expand_valid_time("2027-05-05T12:00:00+00:00/PT3H"),
            Some((start, 3))
        );
        assert_eq!(
            expand_valid_time("2027-05-05T12:00:00+00:00/P1DT6H").map(|(_, hours)| hours),
            Some(30)
        );
        assert_eq!(
            expand_valid_time("2027-05-05T12:00:00+00:00/P2D").map(|(_, hours)| hours),
            Some(48)
        );
        assert_eq!(
            expand_valid_time("2027-05-05T08:00:00-04:00/PT30M"),
            Some((start, 1))
        );
        assert_eq!(expand_valid_time("nonsense"), None);
        assert_eq!(expand_valid_time("2027-05-05T12:00:00+00:00/P"), None);
    }

    #[test]
    fn the_grid_parses_to_hourly_bearings_and_meters_per_second() {
        let start = utc(2027, 5, 5, 12);
        let forecast = WindForecast::parse_grid(GRID.as_bytes())
            .expect("JSON")
            .expect("wind");
        assert_eq!(forecast.start_ms, start);
        assert_eq!(forecast.from_deg, [270.0, 270.0, 0.0]);
        assert_eq!(forecast.speed, [5.0, 5.0, 5.0]);
        assert_eq!(
            forecast.wind_at(start + 90 * 60 * 1000, start),
            Some(Wind {
                from_deg: 270.0,
                speed: 5.0
            })
        );
        assert_eq!(forecast.wind_at(start + 3 * HOUR_MS, start), None);
        assert_eq!(forecast.wind_at(start - 1, start), None);
        assert_eq!(WindForecast::parse_grid(br#"{"properties": {}}"#), Ok(None));
        assert!(WindForecast::parse_grid(b"not json").is_err());
    }

    #[test]
    fn a_date_more_than_a_week_out_has_no_wind_even_inside_the_forecasts_span() {
        let start = utc(2027, 5, 5, 12);
        let long = WindForecast {
            start_ms: start,
            from_deg: vec![90.0; 24 * 9],
            speed: vec![4.0; 24 * 9],
        };
        assert!(long.wind_at(start + 6 * 24 * HOUR_MS, start).is_some());
        assert_eq!(long.wind_at(start + 8 * 24 * HOUR_MS, start), None);
        assert_eq!(wind_line(None), "No wind forecast for this time");
    }

    #[test]
    fn each_city_takes_its_own_point_and_the_bay_its_nearer_side() {
        assert_eq!(nearest_point(40.75, -73.98).id, "nyc-manhattan");
        assert_eq!(nearest_point(40.59, -74.13).id, "nyc-staten-island");
        assert_eq!(nearest_point(38.63, -90.2).id, "stl-downtown");
        assert_eq!(nearest_point(37.76, -122.47).id, "sf-ocean");
        assert_eq!(nearest_point(37.81, -122.27).id, "sf-oakland");
    }

    #[test]
    fn the_tail_is_off_in_calm_air_and_full_from_five_meters_per_second() {
        assert_eq!(tail_weight(0.0), 0.0);
        assert_eq!(tail_weight(1.0), 0.0);
        assert!((tail_weight(3.0) - 0.5).abs() < 1e-12);
        assert_eq!(tail_weight(5.0), 1.0);
        assert_eq!(tail_weight(9.0), 1.0);
        assert_eq!(
            wind_line(Some(Wind {
                from_deg: 268.0,
                speed: 5.0
            })),
            "Wind from the west, 11 mph"
        );
        assert_eq!(
            wind_line(Some(Wind {
                from_deg: 0.0,
                speed: 0.5
            })),
            "Calm air: pollen stays near its trees"
        );
    }
}
