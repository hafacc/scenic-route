//! Where the sun is: `getPosition` of suncalc 2.1.1 as the web bundles it, and the shadow-bin
//! geometry of web/src/shade/sun.ts.

const RAD: f64 = std::f64::consts::PI / 180.0;
const DAY_MS: f64 = 1000.0 * 60.0 * 60.0 * 24.0;
const J1970: f64 = 2_440_588.0;
const J2000: f64 = 2_451_545.0;
const DECL_MAX_DEG: f64 = 23.44;
const SEASON_BANDS: f64 = 6.0;

fn to_days(epoch_ms: f64) -> f64 {
    epoch_ms / DAY_MS - 0.5 + J1970 - J2000
}

// Espenak & Meeus' fits for TT minus UT, in seconds.
fn delta_t(days: f64) -> f64 {
    let year = 2000.0 + days / 365.2425;
    if year < 1920.0 {
        let years = year - 1900.0;
        -2.79 + years * (1.494119 + years * (-0.0598939 + years * (0.0061966 - years * 0.000197)))
    } else if year < 1941.0 {
        let years = year - 1920.0;
        21.20 + years * (0.84493 + years * (-0.076100 + years * 0.0020936))
    } else if year < 1961.0 {
        let years = year - 1950.0;
        29.07 + years * (0.407 + years * (-1.0 / 233.0 + years / 2547.0))
    } else if year < 1986.0 {
        let years = year - 1975.0;
        45.45 + years * (1.067 + years * (-1.0 / 260.0 - years / 718.0))
    } else if year < 2005.0 {
        let years = year - 2000.0;
        63.86
            + years
                * (0.3345
                    + years
                        * (-0.060374
                            + years * (0.0017275 + years * (0.000651814 + years * 0.00002373599))))
    } else if year < 2050.0 {
        let years = year - 2000.0;
        62.92 + years * (0.32217 + years * 0.005589)
    } else {
        let centuries = (year - 1820.0) / 100.0;
        -20.0 + 32.0 * centuries * centuries - 0.5628 * (2150.0 - year)
    }
}

fn to_days_tt(days: f64) -> f64 {
    days + delta_t(days) / 86400.0
}

fn azimuth(hour: f64, phi: f64, dec: f64) -> f64 {
    (libm::atan2(
        libm::sin(hour),
        libm::cos(hour) * libm::sin(phi) - libm::tan(dec) * libm::cos(phi),
    ) / RAD
        + 540.0)
        % 360.0
}

fn altitude(hour: f64, phi: f64, dec: f64) -> f64 {
    libm::asin(libm::sin(phi) * libm::sin(dec) + libm::cos(phi) * libm::cos(dec) * libm::cos(hour))
}

fn sidereal_time(days: f64, west: f64) -> f64 {
    RAD * (280.46061837 + 360.98564736629 * days) - west
}

fn astro_refraction(height: f64) -> f64 {
    let height = if height < 0.0 { 0.0 } else { height };
    0.0002967 / libm::tan(height + 0.00312536 / (height + 0.08901179))
}

// Right ascension and declination, Meeus ch. 25, on days since J2000 in TT.
fn sun_coords(days: f64) -> (f64, f64) {
    let centuries = days / 36525.0;
    let mean_longitude = RAD * (280.46646 + centuries * (36000.76983 + centuries * 0.0003032));
    let anomaly = RAD * (357.52911 + centuries * (35999.05029 - centuries * 0.0001537));
    let sin_anomaly = libm::sin(anomaly);
    let cos_anomaly = libm::cos(anomaly);
    let center = RAD
        * ((1.914602 - centuries * (0.004817 + centuries * 0.000014)) * sin_anomaly
            + (0.019993 - 0.000101 * centuries) * 2.0 * sin_anomaly * cos_anomaly
            + 0.000289 * sin_anomaly * (3.0 - 4.0 * sin_anomaly * sin_anomaly));
    let node = RAD * (125.04 - 1934.136 * centuries);
    let longitude = mean_longitude + center - RAD * (0.00569 + 0.00478 * libm::sin(node));
    let obliquity = RAD
        * (23.439291
            - centuries * (0.0130042 + centuries * (0.00000016 - centuries * 0.000000504)))
        + RAD * 0.00256 * libm::cos(node);
    (
        libm::atan2(
            libm::cos(obliquity) * libm::sin(longitude),
            libm::cos(longitude),
        ),
        libm::asin(libm::sin(obliquity) * libm::sin(longitude)),
    )
}

/// The sun's apparent elevation and its azimuth clockwise from north, both in degrees.
pub(crate) fn sun_position(epoch_ms: f64, lat: f64, lng: f64) -> (f64, f64) {
    let west = RAD * -lng;
    let phi = RAD * lat;
    let days = to_days(epoch_ms);
    let (right_ascension, declination) = sun_coords(to_days_tt(days));
    let hour = sidereal_time(days, west) - right_ascension;
    let height = altitude(hour, phi, declination);
    let elevation = (height + astro_refraction(height)) / RAD;
    let azimuth = azimuth(hour, phi, declination);
    (elevation, ((azimuth % 360.0) + 360.0) % 360.0)
}

/// The declination a sun at this elevation and azimuth has, seen from `lat`, in degrees.
pub(crate) fn declination_of(elevation_deg: f64, azimuth_deg: f64, lat_deg: f64) -> f64 {
    let elevation = elevation_deg * RAD;
    let azimuth = azimuth_deg * RAD;
    let lat = lat_deg * RAD;
    let sin_decl = libm::sin(lat) * libm::sin(elevation)
        + libm::cos(lat) * libm::cos(elevation) * libm::cos(azimuth);
    libm::asin(sin_decl.clamp(-1.0, 1.0)) / RAD
}

/// The hour angle in degrees: 0 at solar noon, negative before it.
pub(crate) fn hour_angle_of(
    elevation_deg: f64,
    azimuth_deg: f64,
    lat_deg: f64,
    decl_deg: f64,
) -> f64 {
    let elevation = elevation_deg * RAD;
    let azimuth = azimuth_deg * RAD;
    let lat = lat_deg * RAD;
    let decl = decl_deg * RAD;
    let sin_hour = (-libm::cos(elevation) * libm::sin(azimuth)) / libm::cos(decl);
    let cos_hour = (libm::sin(elevation) - libm::sin(lat) * libm::sin(decl))
        / (libm::cos(lat) * libm::cos(decl));
    libm::atan2(sin_hour, cos_hour) / RAD
}

/// The shade bins' season band for a declination.
pub(crate) fn season_band(decl_deg: f64) -> i64 {
    let fraction = (decl_deg + DECL_MAX_DEG) / (2.0 * DECL_MAX_DEG);
    ((fraction * SEASON_BANDS).floor() as i64).clamp(0, SEASON_BANDS as i64 - 1)
}

/// The shade bins' season band (0 to 5) the sun is in at an instant, in milliseconds since the
/// epoch.
pub fn season_at(epoch_ms: i64) -> u32 {
    let (_, declination) = sun_coords(to_days_tt(to_days(epoch_ms as f64)));
    season_band(declination / RAD) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noon_in_new_york_in_spring_is_high_and_south() {
        // 2027-04-21 12:57 EDT, close to solar noon.
        let (elevation, azimuth) = sun_position(1_808_326_620_000.0, 40.7, -74.0);
        assert!(elevation > 55.0 && elevation < 65.0, "{elevation}");
        assert!(azimuth > 170.0 && azimuth < 190.0, "{azimuth}");
    }

    #[test]
    fn bands_split_the_declinations() {
        assert_eq!(season_band(-DECL_MAX_DEG), 0);
        assert_eq!(season_band(DECL_MAX_DEG), 5);
        assert_eq!(season_band(0.0), 3);
    }

    #[test]
    fn the_solstices_are_the_outer_bands() {
        // 2026-06-21 and 2026-12-21, noon UTC.
        assert_eq!(season_at(1_782_043_200_000), 5);
        assert_eq!(season_at(1_797_854_400_000), 0);
    }
}
