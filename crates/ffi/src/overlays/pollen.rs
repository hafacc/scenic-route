//! The pollen wash: the day's flowering in the region's pollen field, leaned by the hour's wind at
//! the forecast point nearest the map's center, as components/pollen-layer.svelte draws it.
//!
//! The wind comes from the National Weather Service, which the app reads (see
//! [`Overlays::set_wind_forecast`]); until a forecast is handed over the pollen is drawn round.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use scenic_core::{
    BloomPhase, POLLEN_LAYERS, POLLEN_MIN_ZOOM, POLLEN_OTHER_SLOT, POLLEN_UNNAMED_COLOR,
    POLLEN_UNNAMED_KEY, PollenFeed, PollenLook, PollenTable, TILE_SIZE, Theme, TileId, WIND_POINTS,
    Wind, WindForecast, bloom_phase, day_of_year, draw_pollen, encode_png, nearest_point,
    pollen_cut, pollen_levels, slot_colors, slot_season, wind_line,
};

use super::clock::local_clock;
use super::genus::palette_css;
use super::{Decoded, Overlays, RegionInfo};
use crate::error::ScenicError;
use crate::records::{LatLng, Wind as WindRecord};

// A route request carries the departure hour's wind and the next two's.
const ROUTE_WIND_HOURS: i64 = 3;
const HOUR_MS: i64 = 3_600_000;
// Past this the magnified source pixels are smaller than a screen pixel's share of nothing.
const MAX_ZOOM: u32 = 22;

/// Where a tree's flowering stands, as the pollen legend labels it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PollenPhase {
    /// Rising toward the peak.
    Early,
    /// At or near full strength.
    Peak,
    /// Past the peak and falling.
    Ending,
}

impl From<BloomPhase> for PollenPhase {
    fn from(phase: BloomPhase) -> Self {
        match phase {
            BloomPhase::Early => Self::Early,
            BloomPhase::Peak => Self::Peak,
            BloomPhase::Ending => Self::Ending,
        }
    }
}

/// One row of the pollen legend (components/pollen-legend.svelte).
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PollenRow {
    /// The key [`Overlays::set_pollen_off`] takes, such as "Ulmus".
    pub key: String,
    /// Its name, such as "Elm".
    pub common: String,
    /// Its swatch, as "#rrggbb".
    pub color: String,
    /// Where its flowering stands on the day, None when it is not in flower.
    pub phase: Option<PollenPhase>,
}

/// One of the fixed places the wind forecast is read for.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct WindPoint {
    /// The id [`Overlays::set_wind_forecast`] takes, such as `nyc-manhattan`.
    pub id: String,
    /// Degrees north.
    pub lat: f64,
    /// Degrees east.
    pub lng: f64,
}

/// The wind forecast points of `region` (five per region, none for one without pollen), whose
/// forecasts the app reads together and hands to [`Overlays::set_wind_forecast`].
///
/// Read each point as the web does (web/src/pollen/wind.ts): ask
/// `https://api.weather.gov/points/<lat>,<lng>`, with both to four decimals, once and keep the
/// answer's `properties.forecastGridData` URL forever; fetch that URL for the forecast, and
/// should it answer 404, look the point up again once and retry. Read all of a region's points
/// together when the map shows the region (and again when the time moves), each at most once an
/// hour; a failed read keeps the forecast held and is tried again on the next ask.
#[uniffi::export]
pub fn wind_points(region: String) -> Vec<WindPoint> {
    WIND_POINTS
        .iter()
        .filter(|point| point.city == region)
        .map(|point| WindPoint {
            id: point.id.to_owned(),
            lat: point.lat,
            lng: point.lng,
        })
        .collect()
}

/// What the pollen layer keeps between tiles.
pub(super) struct PollenState {
    // Each region's pollen table from the manifest, None for a region without one.
    tables: Mutex<HashMap<String, Option<PollenTable>>>,
    // This year's flowering dates per region, None where the feed is missing or unreadable.
    feeds: Mutex<HashMap<String, Option<PollenFeed>>>,
    forecasts: Mutex<HashMap<&'static str, Option<WindForecast>>>,
    // The forecast point nearest the map's center.
    view_point: Mutex<&'static str>,
    // A debug build's fixed wind, which wins over every forecast.
    wind_override: Mutex<Option<Wind>>,
    // The keys the legend switched off.
    off: Mutex<BTreeSet<String>>,
}

impl Default for PollenState {
    fn default() -> Self {
        Self {
            tables: Mutex::default(),
            feeds: Mutex::default(),
            forecasts: Mutex::default(),
            view_point: Mutex::new(WIND_POINTS[0].id),
            wind_override: Mutex::new(None),
            off: Mutex::default(),
        }
    }
}

impl PollenState {
    /// Drops every region's flowering dates.
    pub(super) fn forget_feeds(&self) {
        self.feeds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_millis() as i64)
}

impl Overlays {
    pub(crate) fn pollen_table(&self, region: &str) -> Result<Option<PollenTable>, ScenicError> {
        let mut tables = self
            .pollen
            .tables
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(table) = tables.get(region) {
            Ok(table.clone())
        } else {
            let table = PollenTable::from_manifest(&self.manifest, region)?;
            tables.insert(region.to_owned(), table.clone());
            Ok(table)
        }
    }

    // The daily feed, read once per feed pointer; a read that fails is tried again on the next
    // tile.
    pub(crate) fn pollen_feed(&self, region: &str) -> Result<Option<PollenFeed>, ScenicError> {
        let version = self.forget_moved_feeds();
        let kept = self
            .pollen
            .feeds
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(region)
            .cloned();
        if let Some(feed) = kept {
            Ok(feed)
        } else {
            let feed = self
                .files
                .read(format!("pollen/{region}.json"))?
                .and_then(|bytes| PollenFeed::parse(&bytes));
            let mut feeds = self
                .pollen
                .feeds
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if self.feeds_current(version) {
                feeds.insert(region.to_owned(), feed.clone());
            }
            Ok(feed)
        }
    }

    // The wind at the set time at the map's point, or None without a forecast for it.
    fn map_wind(&self) -> Option<Wind> {
        if let Some(wind) = *self
            .pollen
            .wind_override
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
        {
            return Some(wind);
        }
        let point = *self
            .pollen
            .view_point
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.pollen
            .forecasts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(point)?
            .as_ref()?
            .wind_at(self.epoch_ms(), now_ms())
    }

    /// The wind a trip from `lat`, `lng` walks in: at the forecast point nearest it, for the hour
    /// of `depart_ms` and the next two; None where unknown. The override wins, as on the map.
    pub(crate) fn winds_at(&self, lat: f64, lng: f64, depart_ms: i64) -> Vec<Option<Wind>> {
        let fixed = *self
            .pollen
            .wind_override
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let point = nearest_point(lat, lng).id;
        let forecasts = self
            .pollen
            .forecasts
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let forecast = forecasts.get(point).and_then(Option::as_ref);
        let now = now_ms();
        (0..ROUTE_WIND_HOURS)
            .map(|hour| {
                fixed.or_else(|| {
                    forecast.and_then(|forecast| forecast.wind_at(depart_ms + hour * HOUR_MS, now))
                })
            })
            .collect()
    }

    // The params the web's layer draws a region's tiles with at the set time, less the slots
    // switched off.
    fn pollen_look(&self, region: &RegionInfo) -> Result<Option<PollenLook>, ScenicError> {
        let Some(table) = self.pollen_table(&region.id)? else {
            return Ok(None);
        };
        let feed = self.pollen_feed(&region.id)?;
        let clock = local_clock(&region.time_zone, self.epoch_ms());
        let levels = pollen_levels(
            &table,
            feed.as_ref(),
            clock.year,
            day_of_year(&clock),
            &self
                .pollen
                .off
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        Ok(Some(PollenLook {
            levels,
            colors: slot_colors(&table),
            wind: self.map_wind(),
        }))
    }

    /// One pollen tile as a PNG, or `None` where nothing is in flower or the field is empty.
    pub(super) fn pollen_tile(
        &self,
        tile: TileId,
        dark: bool,
        ratio: u32,
    ) -> Result<Option<Vec<u8>>, ScenicError> {
        if !(POLLEN_MIN_ZOOM..=MAX_ZOOM).contains(&tile.z) {
            return Ok(None);
        }
        let Some(region) = self.region_at(tile, "pollen") else {
            return Ok(None);
        };
        let Some(look) = self.pollen_look(region)? else {
            return Ok(None);
        };
        let layers = look.layers();
        if layers.is_empty() {
            return Ok(None);
        }
        let cut = pollen_cut(tile);
        let mut decoded: Vec<Vec<Decoded>> = vec![Vec::new(); POLLEN_LAYERS];
        for &layer in &layers {
            decoded[layer] = cut
                .sources()
                .into_iter()
                .map(|source| {
                    source.map_or(Ok(None), |TileId { z, x, y }| {
                        self.decoded(&format!("tiles/pollen-field/{layer}/{z}/{x}/{y}.webp"))
                    })
                })
                .collect::<Result<_, ScenicError>>()?;
        }
        let sources: Vec<Vec<Option<&[u8]>>> = decoded
            .iter()
            .map(|tiles| {
                tiles
                    .iter()
                    .map(|pixels| pixels.as_deref().map(Vec::as_slice))
                    .collect()
            })
            .collect();
        let theme = if dark { Theme::Dark } else { Theme::Light };
        Ok(
            draw_pollen(&cut, tile, &sources, &look, theme, ratio).map(|pixels| {
                let side = TILE_SIZE * ratio as usize;
                encode_png(side, side, &pixels)
            }),
        )
    }
}

#[uniffi::export]
impl Overlays {
    /// Keeps the wind forecast of the point `point_id` (one of [`wind_points`]): `grid` is the
    /// body of its `forecastGridData` URL as fetched, whose hourly wind leans the pollen tail.
    ///
    /// A grid with no wind in it clears the point's forecast; bytes that are not JSON, or an
    /// unknown point, raise an error and keep what was held.
    pub fn set_wind_forecast(&self, point_id: String, grid: Vec<u8>) -> Result<(), ScenicError> {
        let Some(point) = WIND_POINTS.iter().find(|point| point.id == point_id) else {
            return Err(ScenicError::Decode {
                reason: format!("no wind point {point_id}"),
            });
        };
        let forecast = WindForecast::parse_grid(&grid)?;
        self.pollen
            .forecasts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(point.id, forecast);
        Ok(())
    }

    /// Sets where the map is centered, which picks the forecast point the pollen tail follows:
    /// the nearest of every region's points. Call it when the camera stops moving.
    pub fn set_view_center(&self, lat: f64, lng: f64) {
        *self
            .pollen
            .view_point
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = nearest_point(lat, lng).id;
    }

    /// Fixes the wind the pollen tail leans on at `from_deg` (degrees clockwise from north it
    /// blows from) and `speed` (m/s) whatever the forecast or the date, as the web's `?wind=`
    /// does under `vite dev`; `None` for either goes back to the forecast. For debug builds.
    pub fn set_wind_override(&self, from_deg: Option<f64>, speed: Option<f64>) {
        *self
            .pollen
            .wind_override
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = from_deg
            .zip(speed)
            .map(|(from_deg, speed)| Wind { from_deg, speed });
    }

    /// The wind a trip from `at` departing at `epoch_ms` is planned with: the departure hour's and
    /// the next two's at the forecast point nearest `at`, None where the forecast says nothing.
    pub fn route_winds(&self, at: LatLng, epoch_ms: i64) -> Vec<Option<WindRecord>> {
        self.winds_at(at.lat, at.lng, epoch_ms)
            .into_iter()
            .map(|wind| wind.map(Into::into))
            .collect()
    }

    /// Whether anything in `region`'s pollen table is in flower on the local day of `epoch_ms`, by
    /// this year's feed dates where read and the typical ones otherwise, as the web's
    /// `pollenInSeason` decides whether to offer the pollen lens; false for a region without one.
    pub fn pollen_in_season(&self, region: String, epoch_ms: i64) -> Result<bool, ScenicError> {
        let Some(info) = self.regions.iter().find(|info| info.id == region) else {
            return Ok(false);
        };
        let Some(table) = self.pollen_table(&region)? else {
            return Ok(false);
        };
        let feed = self.pollen_feed(&region)?;
        let clock = local_clock(&info.time_zone, epoch_ms);
        let levels = pollen_levels(
            &table,
            feed.as_ref(),
            clock.year,
            day_of_year(&clock),
            &BTreeSet::new(),
        );
        Ok(table
            .slots
            .iter()
            .any(|slot| levels.get(slot.slot).is_some_and(|level| *level > 0.0)))
    }

    /// Leaves the trees with these keys (a [`PollenRow`]'s) out of the pollen wash, every other
    /// one in; nothing is off until this is called. The app re-requests the pollen tiles after a
    /// change.
    pub fn set_pollen_off(&self, keys: Vec<String>) {
        *self
            .pollen
            .off
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = keys.into_iter().collect();
    }

    /// The pollen legend's rows for `region` on the local day of `epoch_ms`: the named trees in
    /// flower in table order, then the named ones that are not, then "Other", then "Unnamed"; empty
    /// for a region without a pollen table.
    ///
    /// The legend lists the trees only when some row has a phase, and says there is no tree pollen
    /// on the date otherwise.
    pub fn pollen_legend(
        &self,
        region: String,
        epoch_ms: i64,
    ) -> Result<Vec<PollenRow>, ScenicError> {
        let Some(info) = self.regions.iter().find(|info| info.id == region) else {
            return Ok(Vec::new());
        };
        let Some(table) = self.pollen_table(&region)? else {
            return Ok(Vec::new());
        };
        let feed = self.pollen_feed(&region)?;
        let clock = local_clock(&info.time_zone, epoch_ms);
        let day = day_of_year(&clock);
        let rows: Vec<(usize, PollenRow)> = table
            .slots
            .iter()
            .map(|slot| {
                let common = if slot.slot == POLLEN_OTHER_SLOT {
                    "Other".to_owned()
                } else {
                    slot.common.clone()
                };
                let season = slot_season(slot, feed.as_ref(), clock.year);
                let row = PollenRow {
                    key: slot.key.clone(),
                    common,
                    color: palette_css(slot.color),
                    phase: bloom_phase(season, day).map(PollenPhase::from),
                };
                (slot.slot, row)
            })
            .collect();
        let named = || rows.iter().filter(|(slot, _)| *slot != POLLEN_OTHER_SLOT);
        let flowering = named().filter(|(_, row)| row.phase.is_some());
        let resting = named().filter(|(_, row)| row.phase.is_none());
        let other = rows.iter().filter(|(slot, _)| *slot == POLLEN_OTHER_SLOT);
        Ok(flowering
            .chain(resting)
            .chain(other)
            .map(|(_, row)| row.clone())
            .chain(std::iter::once(PollenRow {
                key: POLLEN_UNNAMED_KEY.to_owned(),
                common: "Unnamed".to_owned(),
                color: palette_css(POLLEN_UNNAMED_COLOR),
                phase: None,
            }))
            .collect())
    }

    /// The pollen legend's line for the wind the tiles lean on, such as "Wind from the west,
    /// 11 mph".
    pub fn wind_line(&self) -> String {
        wind_line(self.map_wind())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use scenic_core::{PollenFeed, pollen_levels};

    use super::super::tests::regions;
    use super::super::{DataFiles, fixture};
    use super::*;

    const MANIFEST: &str = "../../shared/tree-cover-manifest.json";

    // The pollen fixture's source tiles and a feed.
    struct Fixtures {
        feed: Option<Vec<u8>>,
    }

    impl DataFiles for Fixtures {
        fn read(&self, path: String) -> Result<Option<Vec<u8>>, ScenicError> {
            if path.starts_with("pollen/") {
                Ok(self.feed.clone())
            } else {
                Ok(std::fs::read(fixture("pollen/sources").join(path)).ok())
            }
        }
    }

    fn overlays(feed: Option<&str>) -> Overlays {
        let manifest =
            std::fs::read(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(MANIFEST))
                .expect("the manifest");
        Overlays::new(
            Arc::new(Fixtures {
                feed: feed.map(|json| json.as_bytes().to_vec()),
            }),
            regions(),
            manifest,
        )
    }

    // 2026-03-21 noon in New York, the fixture's day.
    const MARCH_21: i64 = 1_774_108_800_000;

    #[test]
    fn the_levels_are_the_regions_day_from_the_feed_when_it_is_this_years() {
        let feed = r#"{"version": 1, "year": 2026, "dates": {"Ulmus": [60, 70, 80]}}"#;
        let overlays = overlays(Some(feed));
        overlays.set_time(MARCH_21);
        let nyc = regions().into_iter().find(|region| region.id == "nyc");
        let look = overlays
            .pollen_look(&nyc.expect("nyc"))
            .expect("read")
            .expect("a table");
        let table = overlays
            .pollen_table("nyc")
            .expect("read")
            .expect("a table");
        let parsed = PollenFeed::parse(feed.as_bytes());
        assert_eq!(
            look.levels,
            pollen_levels(&table, parsed.as_ref(), 2026, 80.0, &BTreeSet::new())
        );
        // The feed ends elm on day 80, so only maple and the rest flower.
        assert_eq!(look.levels[0], 0.0);
        assert!(look.levels[1] > 0.0);
        assert_eq!(look.colors[0], 8);
        assert_eq!(look.wind, None);
    }

    // 2026-04-25 noon in New York: elm is over, ginkgo and mulberry not yet out.
    const APRIL_25: i64 = 1_777_132_800_000;

    #[test]
    fn the_legend_lists_the_flowering_first_as_the_web_does() {
        let overlays = overlays(None);
        let rows = overlays
            .pollen_legend("nyc".to_owned(), APRIL_25)
            .expect("read");
        let names: Vec<_> = rows.iter().map(|row| row.common.as_str()).collect();
        assert_eq!(
            names,
            [
                "Maple",
                "Birch",
                "Ash",
                "Zelkova",
                "Planetree",
                "Oak",
                "Elm",
                "Ginkgo",
                "Mulberry",
                "Pine",
                "Other",
                "Unnamed"
            ]
        );
        assert_eq!(rows[0].phase, Some(PollenPhase::Ending));
        assert_eq!(rows[1].phase, Some(PollenPhase::Peak));
        assert_eq!(rows[6].phase, None);
        assert_eq!(rows[10].phase, Some(PollenPhase::Peak));
        assert_eq!(rows[0].key, "Acer");
        assert_eq!(rows[0].color, "#f4cf1f");
        assert_eq!(
            rows[11],
            PollenRow {
                key: "unnamed".to_owned(),
                common: "Unnamed".to_owned(),
                color: "#8ea889".to_owned(),
                phase: None,
            }
        );
        assert!(
            overlays
                .pollen_legend("la".to_owned(), APRIL_25)
                .expect("read")
                .is_empty()
        );
    }

    #[test]
    fn a_tree_switched_off_leaves_the_wash() {
        let overlays = overlays(None);
        overlays.set_time(APRIL_25);
        let nyc = regions().into_iter().find(|region| region.id == "nyc");
        let nyc = nyc.expect("nyc");
        let level = |overlays: &Overlays| {
            overlays
                .pollen_look(&nyc)
                .expect("read")
                .expect("a table")
                .levels[1]
        };
        assert!(level(&overlays) > 0.0);
        overlays.set_pollen_off(vec!["Acer".to_owned()]);
        assert_eq!(level(&overlays), 0.0);
        overlays.set_pollen_off(Vec::new());
        assert!(level(&overlays) > 0.0);
    }

    #[test]
    fn the_tail_follows_the_forecast_nearest_the_center() {
        let overlays = overlays(None);
        let grid = br#"{"properties": {
            "windDirection": {"values": [{"validTime": "2026-03-21T12:00:00+00:00/PT6H", "value": 250}]},
            "windSpeed": {"uom": "wmoUnit:km_h-1", "values": [{"validTime": "2026-03-21T12:00:00+00:00/PT6H", "value": 14.4}]}}}"#;
        overlays
            .set_wind_forecast("nyc-brooklyn".to_owned(), grid.to_vec())
            .expect("parsed");
        assert!(
            overlays
                .set_wind_forecast("nyc-brooklyn".to_owned(), b"<html>".to_vec())
                .is_err()
        );
        assert!(
            overlays
                .set_wind_forecast("atlantis".to_owned(), grid.to_vec())
                .is_err()
        );
        overlays.set_time(MARCH_21 + 3_600_000);
        assert_eq!(overlays.map_wind(), None);
        overlays.set_view_center(40.66, -73.94);
        assert_eq!(
            overlays.map_wind(),
            Some(Wind {
                from_deg: 250.0,
                speed: 4.0
            })
        );
        assert_eq!(overlays.wind_line(), "Wind from the west, 9 mph");
        assert_eq!(wind_points("sf".to_owned()).len(), 5);
        assert!(wind_points("la".to_owned()).is_empty());
    }

    #[test]
    fn an_override_wins_over_the_forecast_and_the_horizon() {
        let overlays = overlays(None);
        // A year past the real clock, where no forecast reaches.
        overlays.set_time(MARCH_21 + 365 * 24 * 3_600_000 * 2);
        assert_eq!(overlays.map_wind(), None);
        overlays.set_wind_override(Some(250.0), Some(4.0));
        assert_eq!(
            overlays.map_wind(),
            Some(Wind {
                from_deg: 250.0,
                speed: 4.0
            })
        );
        overlays.set_wind_override(None, Some(4.0));
        assert_eq!(overlays.map_wind(), None);
    }

    #[test]
    fn the_season_is_the_feeds_this_year_and_the_typical_dates_otherwise() {
        // 2026-12-21 noon in New York: nothing flowers.
        const DECEMBER_21: i64 = 1_797_872_400_000;
        let typical = overlays(None);
        assert_eq!(
            typical.pollen_in_season("nyc".to_owned(), MARCH_21),
            Ok(true)
        );
        assert_eq!(
            typical.pollen_in_season("nyc".to_owned(), DECEMBER_21),
            Ok(false)
        );
        assert_eq!(
            typical.pollen_in_season("atlantis".to_owned(), MARCH_21),
            Ok(false)
        );
        // A feed that puts every slot's season in the summer empties March.
        let table = typical.pollen_table("nyc").expect("read").expect("a table");
        let dates: Vec<String> = table
            .slots
            .iter()
            .map(|slot| format!("\"{}\": [180, 190, 200]", slot.key))
            .collect();
        let feed = format!(
            r#"{{"version": 1, "year": 2026, "dates": {{{}}}}}"#,
            dates.join(", ")
        );
        let summer = overlays(Some(&feed));
        assert_eq!(
            summer.pollen_in_season("nyc".to_owned(), MARCH_21),
            Ok(false)
        );
        // Last year's feed is not this year's: the typical dates again.
        let stale = overlays(Some(&feed.replace("2026", "2025")));
        assert_eq!(stale.pollen_in_season("nyc".to_owned(), MARCH_21), Ok(true));
    }

    #[test]
    fn a_tile_draws_the_day_and_out_of_season_draws_nothing() {
        let overlays = overlays(None);
        overlays.set_time(MARCH_21);
        let png = overlays
            .tile("pollen".to_owned(), 16, 19_302, 24_622, false, 2)
            .expect("drawn")
            .expect("in flower");
        assert_eq!(&png[16..24], &[0, 0, 2, 0, 0, 0, 2, 0]);
        // Late December: nothing flowers.
        overlays.set_time(1_798_200_000_000);
        assert_eq!(
            overlays.tile("pollen".to_owned(), 16, 19_302, 24_622, false, 2),
            Ok(None)
        );
    }
}
