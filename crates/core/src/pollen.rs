//! The day's tree pollen per edge (PLNE v1 rows composited with the flowering calendar); a port of
//! web/src/routing/pollen.ts, web/src/pollen/calendar.ts, feed.ts and scale.ts, less the wind lean.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::Read;

use serde::Deserialize;

use crate::bytes::Reader;
use crate::calendar::LocalClock;
use crate::error::{DecodeError, check_version};

const MAGIC: &str = "PLNE";
const FORMAT_VERSION: u32 = 1;
const HEADER_BYTES: usize = 12;
/// Slots 0..9 named genera, 10 "other wind-pollinated", 11 unnamed canopy.
pub const SLOTS: usize = 12;
/// The "other wind-pollinated" slot, which the legend calls "Other".
pub const OTHER_SLOT: usize = 10;
const UNNAMED_SLOT: usize = 11;
/// The key the legend toggles the unnamed canopy by.
pub const UNNAMED_KEY: &str = "unnamed";
// A level from here up reads as the peak.
const PEAK_STATE: f64 = 0.7;
// FULL_DENSITY and FULL_COVER in crates/tiler/src/pollen_field.rs.
const FULL_DENSITY: f64 = 1.0;
const FULL_COVER: f64 = 1.0;
/// The summed level the map draws at full strength and the router charges in full.
pub const DISPLAY_FULL: f64 = 0.5;
const DAYS_BEFORE_MONTH: [u32; 12] = [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];

/// A flowering season as non-leap days of the year: start, peak, end.
pub type Season = [f64; 3];

/// One named slot of a city's pollen table.
#[derive(Clone, Debug, Deserialize)]
pub struct PollenSlot {
    /// Which of the twelve slots, 0..10.
    pub slot: usize,
    /// The genus key the legend toggles and the feed dates.
    pub key: String,
    /// The legend's name for it, such as "Elm".
    #[serde(default)]
    pub common: String,
    /// The season when the feed has no date for this year.
    pub typical: Season,
    /// Its share of the unnamed canopy's mix.
    pub mix: f64,
    /// The genus palette index the map draws it in.
    #[serde(default)]
    pub color: usize,
}

/// A city's pollen table, from web/src/tree-cover/manifest.json.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PollenTable {
    /// The named slots.
    pub slots: Vec<PollenSlot>,
    /// How much the unnamed canopy counts.
    pub unnamed_weight: f64,
}

impl PollenTable {
    /// The city's table from the tree-cover manifest's JSON, or None for a city without one.
    pub fn from_manifest(json: &[u8], city: &str) -> Result<Option<Self>, DecodeError> {
        #[derive(Deserialize)]
        struct Field {
            pollen: Option<PollenTable>,
        }
        #[derive(Deserialize)]
        struct City {
            id: String,
            field: Option<Field>,
        }
        #[derive(Deserialize)]
        struct Manifest {
            cities: Vec<City>,
        }
        let manifest: Manifest = serde_json::from_slice(json)
            .map_err(|error| DecodeError::Invalid(error.to_string()))?;
        Ok(manifest
            .cities
            .into_iter()
            .find(|entry| entry.id == city)
            .and_then(|entry| entry.field)
            .and_then(|field| field.pollen))
    }
}

/// This year's flowering dates from the daily job, `pollen/<city>.json`.
#[derive(Clone, Debug)]
pub struct PollenFeed {
    year: i64,
    dates: HashMap<String, Season>,
}

impl PollenFeed {
    /// Parses the feed; None for one the web would also ignore (wrong version or shape).
    pub fn parse(json: &[u8]) -> Option<Self> {
        #[derive(Deserialize)]
        struct Raw {
            version: serde_json::Value,
            year: serde_json::Value,
            dates: HashMap<String, Season>,
        }
        let raw: Raw = serde_json::from_slice(json).ok()?;
        let year = raw.year.as_f64()?;
        (raw.version.as_f64() == Some(1.0) && year.fract() == 0.0).then_some(Self {
            year: year as i64,
            dates: raw.dates,
        })
    }
}

/// `routing/pollen/<city>/index.json`: which slots carry anything.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PollenIndex {
    /// The graph edge count the rows were written for.
    pub edge_count: usize,
    /// The greatest byte in each slot's row.
    pub max_byte: Vec<u8>,
}

impl PollenIndex {
    /// Parses the index JSON.
    pub fn parse(json: &[u8]) -> Result<Self, DecodeError> {
        serde_json::from_slice(json).map_err(|error| DecodeError::Invalid(error.to_string()))
    }
}

/// One slot's per-edge row from `routing/<city>/<slot>.bin.gz`, ungzipped.
pub fn decode_pollen_row(
    bytes: &[u8],
    slot: usize,
    edge_count: usize,
) -> Result<Vec<u8>, DecodeError> {
    let reader = Reader::new(bytes, "pollen row");
    reader.magic(0, MAGIC)?;
    check_version("pollen row", u32::from(reader.u16(4)?), FORMAT_VERSION)?;
    let found = usize::from(reader.u8(6)?);
    if found != slot {
        return Err(DecodeError::Invalid(format!(
            "pollen row for slot {found}, asked for {slot}"
        )));
    }
    let count = reader.usize(8)?;
    if count != edge_count {
        return Err(DecodeError::Invalid(format!(
            "pollen rows carry {count} edges, the routing graph {edge_count}"
        )));
    }
    // The round core is the first row whatever the file carries after it.
    Ok(reader.slice(HEADER_BYTES, edge_count)?.to_vec())
}

/// Ungzips a `.bin.gz` file as the web's DecompressionStream does.
pub fn gunzip(bytes: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(bytes)
        .read_to_end(&mut out)
        .map_err(|error| DecodeError::Invalid(format!("not gzip: {error}")))?;
    Ok(out)
}

/// A local date as a non-leap day of the year, January 1 = 1; February 29 reads as March 1.
pub fn day_of_year(clock: &LocalClock) -> f64 {
    f64::from(DAYS_BEFORE_MONTH[(clock.month as usize).clamp(1, 12) - 1] + clock.day)
}

/// Where a flowering season stands on a day, as the pollen legend labels it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BloomPhase {
    /// Rising toward the peak.
    Early,
    /// At or near full strength.
    Peak,
    /// Past the peak and falling.
    Ending,
}

/// The phase of `season` on `day`, or None outside it (calendar.ts `phase`).
pub fn bloom_phase(season: Season, day: f64) -> Option<BloomPhase> {
    let state = bloom_state(season, day);
    if state <= 0.0 {
        None
    } else if state >= PEAK_STATE {
        Some(BloomPhase::Peak)
    } else if day < season[1] {
        Some(BloomPhase::Early)
    } else {
        Some(BloomPhase::Ending)
    }
}

/// A slot's season in `year`: the feed's dates when the feed is that year's and has them, the
/// typical ones otherwise.
pub fn slot_season(slot: &PollenSlot, feed: Option<&PollenFeed>, year: i32) -> Season {
    feed.filter(|feed| feed.year == i64::from(year))
        .and_then(|feed| feed.dates.get(&slot.key))
        .copied()
        .unwrap_or(slot.typical)
}

/// 0..1: a raised cosine from start up to peak and down to end, 0 outside.
pub fn bloom_state([start, peak, end]: Season, day: f64) -> f64 {
    if day <= start || day >= end {
        0.0
    } else if day <= peak {
        0.5 - 0.5 * libm::cos((std::f64::consts::PI * (day - start)) / (peak - start))
    } else {
        0.5 + 0.5 * libm::cos((std::f64::consts::PI * (day - peak)) / (end - peak))
    }
}

/// Each slot's level on `day`: its flowering state, 0 when switched off, and slot 11 the canopy mix.
pub fn pollen_levels(
    table: &PollenTable,
    feed: Option<&PollenFeed>,
    year: i32,
    day: f64,
    off: &BTreeSet<String>,
) -> [f64; SLOTS] {
    let mut levels = [0.0; SLOTS];
    let mut unnamed = 0.0;
    for slot in &table.slots {
        let state = bloom_state(slot_season(slot, feed, year), day);
        let level = if off.contains(&slot.key) { 0.0 } else { state };
        if let Some(entry) = levels.get_mut(slot.slot) {
            *entry = level;
        }
        unnamed += slot.mix * level;
    }
    levels[UNNAMED_SLOT] = if off.contains(UNNAMED_KEY) {
        0.0
    } else {
        table.unnamed_weight * unnamed
    };
    levels
}

pub(crate) fn full_scale(slot: usize) -> f64 {
    if slot == UNNAMED_SLOT {
        FULL_COVER
    } else {
        FULL_DENSITY
    }
}

pub(crate) fn dequantize(byte: u8, full: f64) -> f64 {
    let root = f64::from(byte) / 255.0;
    root * root * full
}

/// What a city's pollen field is built from; rows are the ungzipped slot files.
pub struct PollenInputs {
    /// The city's table.
    pub table: PollenTable,
    /// This year's dates, when the feed could be read.
    pub feed: Option<PollenFeed>,
    /// Which slots carry anything.
    pub index: PollenIndex,
    /// Ungzipped slot files by slot; only the slots a day needs are read.
    pub rows: BTreeMap<usize, Vec<u8>>,
}

impl PollenInputs {
    fn levels(&self, clock: &LocalClock, off: &BTreeSet<String>) -> [f64; SLOTS] {
        pollen_levels(
            &self.table,
            self.feed.as_ref(),
            clock.year,
            day_of_year(clock),
            off,
        )
    }

    // The slots in flower with anything on them, the only rows a day's field reads.
    fn slots_with(&self, levels: &[f64; SLOTS]) -> Vec<usize> {
        (0..SLOTS)
            .filter(|&slot| {
                levels[slot] > 0.0 && self.index.max_byte.get(slot).copied().unwrap_or(0) > 0
            })
            .collect()
    }

    /// The slot rows a day's field reads that `rows` does not hold yet.
    pub fn missing_rows(&self, clock: &LocalClock, off: &BTreeSet<String>) -> Vec<usize> {
        self.slots_with(&self.levels(clock, off))
            .into_iter()
            .filter(|slot| !self.rows.contains_key(slot))
            .collect()
    }
}

const HOUR_MS: f64 = 60.0 * 60.0 * 1000.0;
const SLOTS_PER_TILE: usize = 3;

/// Rows leaned by each route hour's wind near a route, and which row each hour of the walk reads.
#[derive(Clone, Debug, PartialEq)]
pub struct PollenWind {
    /// One full row per distinct wind, the core with the near edges recomputed.
    pub rows: Vec<Vec<u8>>,
    /// Per hour from the departure's: a row index, or None for the core.
    pub hour_row: Vec<Option<usize>>,
    /// The departure instant the hours count from, epoch ms.
    pub depart_ms: f64,
}

/// One day's pollen charge per edge, 0..255.
pub struct PollenField {
    pub(crate) row: Vec<u8>,
    pub(crate) levels: [f64; SLOTS],
    pub(crate) layers: Vec<usize>,
    pub(crate) wind: Option<PollenWind>,
}

impl PollenField {
    /// The day's field, or None when nothing switched on is in flower.
    pub fn build(
        inputs: &PollenInputs,
        edge_count: usize,
        clock: &LocalClock,
        off: &BTreeSet<String>,
    ) -> Result<Option<Self>, DecodeError> {
        let levels = inputs.levels(clock, off);
        if inputs.index.edge_count != edge_count {
            return Err(DecodeError::Invalid(format!(
                "pollen index carries {} edges, the routing graph {edge_count}",
                inputs.index.edge_count
            )));
        }
        let slots = inputs.slots_with(&levels);
        if slots.is_empty() {
            return Ok(None);
        }
        let mut rows = Vec::with_capacity(slots.len());
        for &slot in &slots {
            let bytes = inputs.rows.get(&slot).ok_or_else(|| {
                DecodeError::Invalid(format!("pollen slot {slot}'s row was not handed over"))
            })?;
            rows.push((slot, decode_pollen_row(bytes, slot, edge_count)?));
        }
        Ok(Some(Self::composite(&rows, &levels, edge_count)))
    }

    /// The day's level per slot.
    pub fn levels(&self) -> &[f64; SLOTS] {
        &self.levels
    }

    /// The packed pollen-field tile layers holding a nonzero level.
    pub fn layers(&self) -> &[usize] {
        &self.layers
    }

    /// The round core: each edge's charge with no wind.
    pub fn row(&self) -> &[u8] {
        &self.row
    }

    /// The wind rows in place, if any.
    pub fn wind(&self) -> Option<&PollenWind> {
        self.wind.as_ref()
    }

    /// Puts wind rows on the field, or takes them off with None.
    pub fn set_wind(&mut self, wind: Option<PollenWind>) {
        self.wind = wind;
    }

    /// The field from decoded slot rows and the day's levels, summed as the map sums a pixel.
    pub(crate) fn composite(
        rows: &[(usize, Vec<u8>)],
        levels: &[f64; SLOTS],
        edge_count: usize,
    ) -> Self {
        // f32, as the TS's Float32Array totals.
        let mut totals = vec![0_f32; edge_count];
        for (slot, row) in rows {
            let level = levels[*slot];
            if level == 0.0 {
                continue;
            }
            let full = full_scale(*slot);
            for (total, &byte) in totals.iter_mut().zip(row) {
                if byte != 0 {
                    *total = (f64::from(*total) + dequantize(byte, full) * level) as f32;
                }
            }
        }
        let row = totals
            .into_iter()
            .map(|total| (255.0 * (f64::from(total) / DISPLAY_FULL).min(1.0)).round() as u8)
            .collect();
        let layers = (0..SLOTS / SLOTS_PER_TILE)
            .filter(|layer| {
                levels[layer * SLOTS_PER_TILE..(layer + 1) * SLOTS_PER_TILE]
                    .iter()
                    .any(|&level| level > 0.0)
            })
            .collect();
        Self {
            row,
            levels: *levels,
            layers,
            wind: None,
        }
    }

    /// The edge's attribute in [0, 1] for the hour the walk reaches it.
    #[inline]
    pub fn attr_at(&self, edge: usize, elapsed_seconds: f64) -> f64 {
        let row = match &self.wind {
            None => &self.row,
            Some(wind) => {
                let hours = ((wind.depart_ms + elapsed_seconds * 1000.0) / HOUR_MS).floor()
                    - (wind.depart_ms / HOUR_MS).floor();
                let last = wind.hour_row.len() as f64 - 1.0;
                let hour = last.min(0_f64.max(hours)) as usize;
                match wind.hour_row.get(hour).copied().flatten() {
                    Some(index) => &wind.rows[index],
                    None => &self.row,
                }
            }
        };
        f64::from(row[edge]) / 255.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blooms_rise_to_the_peak_and_fall_to_the_end() {
        let season = [100.0, 110.0, 130.0];
        assert_eq!(bloom_state(season, 100.0), 0.0);
        assert_eq!(bloom_state(season, 110.0), 1.0);
        assert!((bloom_state(season, 120.0) - 0.5).abs() < 1e-12);
        assert_eq!(bloom_state(season, 130.0), 0.0);
    }

    #[test]
    fn composites_dequantized_levels() {
        let rows = vec![(0, vec![0, 255, 128])];
        let mut levels = [0.0; SLOTS];
        levels[0] = 0.25;
        let field = PollenField::composite(&rows, &levels, 3);
        assert_eq!(field.row, vec![0, 128, 32]);
    }
}
