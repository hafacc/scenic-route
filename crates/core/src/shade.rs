//! The departure's sun and shade per edge: the shade bins (SHDB v2) blended along the walk's
//! schedule; a port of web/src/routing/shade.ts.

use serde::Deserialize;

use crate::bytes::Reader;
use crate::error::{DecodeError, check_version};
use crate::js::js_round;
use crate::sun::{declination_of, hour_angle_of, season_band, sun_position};

const MAGIC: &str = "SHDB";
const FORMAT_VERSION: u32 = 2;
const HEADER_BYTES: usize = 12;
// At or below this the sun is down and there is no shade to bias.
const HORIZON_DEG: f64 = 0.5;
/// The schedule's step: the sun moves about 1.25 degrees in it, well under a bin.
pub const SCHEDULE_STEP_SECONDS: f64 = 300.0;
const SCHEDULE_HORIZON_SECONDS: f64 = 4.0 * 3600.0;
/// Buckets in the schedule; past the last the sun freezes.
pub const SCHEDULE_BUCKETS: usize = (SCHEDULE_HORIZON_SECONDS / SCHEDULE_STEP_SECONDS) as usize + 1;

/// The schedule bucket a point `elapsed_seconds` into the walk reads, shared with the shed field.
pub fn schedule_bucket(elapsed_seconds: f64) -> usize {
    let clamped = if elapsed_seconds > 0.0 {
        elapsed_seconds
    } else {
        0.0
    };
    let bucket = js_round(clamped / SCHEDULE_STEP_SECONDS) as usize;
    bucket.min(SCHEDULE_BUCKETS - 1)
}

/// One synthesized sun position the bake shaded the edges for.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShadeBin {
    /// The bin's file number.
    pub index: usize,
    /// Its season band.
    pub season: f64,
    /// Its hour angle, degrees.
    pub hour_angle: f64,
    /// Its sun elevation, degrees.
    pub elevation: f64,
    /// Its sun azimuth, degrees.
    pub azimuth: f64,
}

/// `routing/shade/<city>/bins.json`: which sun positions a city's bins were baked for.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShadeBins {
    /// Must equal the routing graph's edge count.
    pub edge_count: usize,
    /// The bins.
    pub bins: Vec<ShadeBin>,
}

impl ShadeBins {
    /// Parses bins.json.
    pub fn parse(json: &[u8]) -> Result<Self, DecodeError> {
        serde_json::from_slice(json)
            .map_err(|error| DecodeError::Invalid(format!("shade bins.json: {error}")))
    }

    /// The bin files a departure's schedule reads, in the order [`ShadeField::build`] loads them,
    /// so a caller that fetches asynchronously can have them ready first.
    pub fn files_for(&self, departure_ms: f64, center: (f64, f64)) -> Vec<usize> {
        let mut files = Vec::new();
        for blend in schedule_blends(&self.bins, departure_ms, center)
            .into_iter()
            .flatten()
        {
            for bin in [blend.nearest, blend.second] {
                let index = self.bins[bin].index;
                if !files.contains(&index) {
                    files.push(index);
                }
            }
        }
        files
    }
}

/// One bin file's per-edge building and tree shade fractions, 0..255.
pub(crate) struct BinFractions {
    pub(crate) buildings: Vec<u8>,
    pub(crate) trees: Vec<u8>,
}

pub(crate) fn decode_bin(bytes: &[u8]) -> Result<BinFractions, DecodeError> {
    let reader = Reader::new(bytes, "shade bin");
    reader.magic(0, MAGIC)?;
    check_version("shade bin", u32::from(reader.u16(4)?), FORMAT_VERSION)?;
    let edge_count = reader.usize(8)?;
    if HEADER_BYTES + 2 * edge_count != bytes.len() {
        return Err(DecodeError::Invalid(format!(
            "shade bin edge count {edge_count} does not match its {}-byte payload",
            bytes.len()
        )));
    }
    Ok(BinFractions {
        buildings: bytes[HEADER_BYTES..HEADER_BYTES + edge_count].to_vec(),
        trees: bytes[HEADER_BYTES + edge_count..].to_vec(),
    })
}

// The same max(0, sin(elevation)) the tile bake folds into its alpha.
fn intensity_of(bin: &ShadeBin) -> f64 {
    0_f64.max(libm::sin(bin.elevation * std::f64::consts::PI / 180.0))
}

// Capped at 127, so |attr| < 1 keeps the cost model's 1 - w*attr positive for |w| <= 1.
fn encode_attr(attr: f64) -> f64 {
    js_round(attr * 128.0).clamp(-127.0, 127.0)
}

struct Blend {
    nearest: usize,
    second: usize,
    nearest_weight: f64,
    second_weight: f64,
}

// Indexes into `bins`; None when the sun is at or below the horizon or the bake has no bins.
fn select_blend(bins: &[ShadeBin], elevation: f64, azimuth: f64, center_lat: f64) -> Option<Blend> {
    if elevation <= HORIZON_DEG || bins.is_empty() {
        return None;
    }
    let declination = declination_of(elevation, azimuth, center_lat);
    let hour_angle = hour_angle_of(elevation, azimuth, center_lat, declination);
    let season = season_band(declination) as f64;
    let in_band: Vec<usize> = (0..bins.len())
        .filter(|&bin| bins[bin].season == season)
        .collect();
    let candidates: Vec<usize> = if in_band.is_empty() {
        (0..bins.len()).collect()
    } else {
        in_band
    };
    let mut nearest = candidates[0];
    let mut second: Option<usize> = None;
    let mut nearest_distance = f64::INFINITY;
    let mut second_distance = f64::INFINITY;
    for &bin in &candidates {
        let distance = (bins[bin].hour_angle - hour_angle).abs();
        if distance < nearest_distance {
            second_distance = nearest_distance;
            second = Some(nearest);
            nearest_distance = distance;
            nearest = bin;
        } else if distance < second_distance {
            second_distance = distance;
            second = Some(bin);
        }
    }
    let total = nearest_distance + second_distance;
    match second {
        Some(second) if total != 0.0 && total.is_finite() => Some(Blend {
            nearest,
            second,
            nearest_weight: second_distance / total,
            second_weight: nearest_distance / total,
        }),
        _ => Some(Blend {
            nearest,
            second: nearest,
            nearest_weight: 1.0,
            second_weight: 0.0,
        }),
    }
}

// Per schedule bucket, the bins the sun's position there blends; None at night.
fn schedule_blends(
    bins: &[ShadeBin],
    departure_ms: f64,
    (center_lat, center_lng): (f64, f64),
) -> Vec<Option<Blend>> {
    if bins.is_empty() {
        return Vec::new();
    }
    (0..SCHEDULE_BUCKETS)
        .map(|bucket| {
            let when = departure_ms + bucket as f64 * SCHEDULE_STEP_SECONDS * 1000.0;
            let (elevation, azimuth) = sun_position(when, center_lat, center_lng);
            select_blend(bins, elevation, azimuth, center_lat)
        })
        .collect()
}

/// Signed sun exposure per edge along the walk's schedule: positive sunlit, negative shaded.
pub struct ShadeField {
    // Per referenced bin, its composited row of encoded attributes.
    pub(crate) rows: Vec<Vec<i8>>,
    // Per bucket: indexes into `rows`, or None at night.
    pub(crate) bin_a: Vec<Option<usize>>,
    pub(crate) bin_b: Vec<usize>,
    // Per bucket: the blend weights, already divided by 128.
    pub(crate) weight_a: Vec<f64>,
    pub(crate) weight_b: Vec<f64>,
    // Per bucket: the blended solar intensity, 0 at night.
    pub(crate) blended: Vec<f64>,
    pub(crate) max_abs: f64,
}

impl ShadeField {
    /// The field for a departure instant, or None when the sun stays down for the whole schedule.
    ///
    /// `load` reads `routing/shade/<city>/<index>.bin`; `canopy_tau` is the share of direct light a
    /// crown stops on the departure's day.
    pub fn build(
        bins: &ShadeBins,
        edge_count: usize,
        departure_ms: f64,
        center: (f64, f64),
        canopy_tau: f64,
        mut load: impl FnMut(usize) -> Result<Vec<u8>, DecodeError>,
    ) -> Result<Option<Self>, DecodeError> {
        if bins.edge_count != edge_count {
            return Err(DecodeError::Invalid(format!(
                "shade edge count {} != graph {edge_count}",
                bins.edge_count
            )));
        }
        if bins.bins.is_empty() {
            return Ok(None);
        }
        // A stale bake passes the edge-count check but collapses to bins[0] at every time.
        if bins
            .bins
            .iter()
            .any(|bin| !bin.hour_angle.is_finite() || bin.season.fract() != 0.0)
        {
            return Err(DecodeError::Invalid(
                "shade bins.json lacks season/hourAngle (stale artifact?)".to_owned(),
            ));
        }
        let mut bin_a = vec![None; SCHEDULE_BUCKETS];
        let mut bin_b = vec![0; SCHEDULE_BUCKETS];
        let mut weight_a = vec![0.0; SCHEDULE_BUCKETS];
        let mut weight_b = vec![0.0; SCHEDULE_BUCKETS];
        let mut blended = vec![0.0; SCHEDULE_BUCKETS];
        // The referenced bins in first-referenced order, as indexes into `bins.bins`.
        let mut order: Vec<usize> = Vec::new();
        let mut intern = |bin: usize| -> usize {
            let index = bins.bins[bin].index;
            match order
                .iter()
                .position(|&seen| bins.bins[seen].index == index)
            {
                Some(position) => position,
                None => {
                    order.push(bin);
                    order.len() - 1
                }
            }
        };
        let mut any_day = false;
        for (bucket, blend) in schedule_blends(&bins.bins, departure_ms, center)
            .into_iter()
            .enumerate()
        {
            let Some(blend) = blend else {
                continue;
            };
            any_day = true;
            bin_a[bucket] = Some(intern(blend.nearest));
            bin_b[bucket] = intern(blend.second);
            weight_a[bucket] = blend.nearest_weight / 128.0;
            weight_b[bucket] = blend.second_weight / 128.0;
            blended[bucket] = (blend.nearest_weight
                * encode_attr(intensity_of(&bins.bins[blend.nearest]))
                + blend.second_weight * encode_attr(intensity_of(&bins.bins[blend.second])))
                / 128.0;
        }
        if !any_day {
            return Ok(None);
        }
        let mut rows = Vec::with_capacity(order.len());
        let mut max_abs: f64 = 0.0;
        for &bin in &order {
            let shade_bin = &bins.bins[bin];
            let fractions = decode_bin(&load(shade_bin.index)?)?;
            if fractions.buildings.len() != edge_count {
                return Err(DecodeError::Invalid(format!(
                    "shade bin edge count {} != graph {edge_count}",
                    fractions.buildings.len()
                )));
            }
            let intensity = intensity_of(shade_bin);
            max_abs = max_abs.max(encode_attr(intensity) / 128.0);
            // What reaches the edge gets past both occlusions: 1 - (1 - buildings)(1 - tau*trees).
            let row = fractions
                .buildings
                .iter()
                .zip(&fractions.trees)
                .map(|(&buildings, &trees)| {
                    let shaded = 1.0
                        - (1.0 - f64::from(buildings) / 255.0)
                            * (1.0 - (canopy_tau * f64::from(trees)) / 255.0);
                    encode_attr(intensity * (1.0 - 2.0 * shaded)) as i8
                })
                .collect();
            rows.push(row);
        }
        Ok(Some(Self {
            rows,
            bin_a,
            bin_b,
            weight_a,
            weight_b,
            blended,
            max_abs,
        }))
    }

    /// The edge's signed attribute at the point of the walk it is reached.
    #[inline]
    pub fn attr_at(&self, edge: usize, elapsed_seconds: f64) -> f64 {
        let bucket = schedule_bucket(elapsed_seconds);
        match self.bin_a[bucket] {
            None => 0.0,
            Some(index_a) => {
                let index_b = self.bin_b[bucket];
                f64::from(self.rows[index_a][edge]) * self.weight_a[bucket]
                    + f64::from(self.rows[index_b][edge]) * self.weight_b[bucket]
            }
        }
    }

    /// The blended solar intensity, which an opaque cover composites as fully shaded.
    #[inline]
    pub fn intensity_at(&self, elapsed_seconds: f64) -> f64 {
        self.blended[schedule_bucket(elapsed_seconds)]
    }

    /// The greatest |attribute|, the shade factor's clip-floor input and the sun chip's full scale.
    pub fn max_abs(&self) -> f64 {
        self.max_abs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buckets_round_and_clamp() {
        assert_eq!(schedule_bucket(-5.0), 0);
        assert_eq!(schedule_bucket(149.0), 0);
        assert_eq!(schedule_bucket(150.0), 1);
        assert_eq!(schedule_bucket(1e9), SCHEDULE_BUCKETS - 1);
    }

    #[test]
    fn files_for_names_the_bins_build_loads_in_order() {
        let bin = |index: usize, hour_angle: f64, elevation: f64| ShadeBin {
            index,
            season: 0.0,
            hour_angle,
            elevation,
            azimuth: 180.0,
        };
        let bins = ShadeBins {
            edge_count: 2,
            bins: (0..12)
                .map(|step| bin(30 + step, -90.0 + 15.0 * step as f64, 40.0))
                .collect(),
        };
        let mut loaded = Vec::new();
        let mut file = b"SHDB".to_vec();
        file.extend([2, 0, 0, 0, 2, 0, 0, 0, 10, 20, 30, 40]);
        // Noon on the 2027 March equinox in New York, so the four hours walk across several bins.
        let departure_ms = 1_805_302_800_000.0;
        let center = (40.7, -74.0);
        ShadeField::build(&bins, 2, departure_ms, center, 0.8, |index| {
            loaded.push(index);
            Ok(file.clone())
        })
        .expect("builds");
        assert!(loaded.len() > 2, "{loaded:?}");
        assert_eq!(bins.files_for(departure_ms, center), loaded);
    }

    #[test]
    fn attributes_cap_at_127() {
        assert_eq!(encode_attr(1.0), 127.0);
        assert_eq!(encode_attr(-1.0), -127.0);
    }
}
