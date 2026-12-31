//! Every overlay the map shows, drawn or gathered by the core for the apps' local tile hook.
//!
//! The style in `shared/basemap/` names each overlay's sources; [`Overlays::tile`] answers a tile
//! of a raster or vector source and [`Overlays::features`] a GeoJSON source's features in one
//! region. Each overlay draws in `<overlay>.rs` beside this file.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use scenic_core::{Graph, GraphIdentity, TileId, decode_webp, tile_overlaps};

use crate::error::ScenicError;
use crate::records::LatLng;

mod clamp;
pub(crate) mod clock;
mod commercial;
mod genus;
mod geojson;
#[cfg(test)]
mod golden_vectors;
mod pollen;
mod sheds;
mod street_data;
#[cfg(test)]
mod timings;
mod tree_cover;
mod tree_cover_lines;
mod tree_dots;
mod walks;

pub use genus::GenusRow;
pub use pollen::{PollenPhase, PollenRow, WindPoint, wind_points};

// Sixteen magnified tiles share a source tile; this keeps a screenful and a pan's worth decoded,
// whichever washes they belong to.
const DECODED_LIMIT: usize = 96;

// A routing graph is tens of megabytes decoded; two let a pan across a region's edge not thrash.
const GRAPH_LIMIT: usize = 2;

/// Reads a data file by its path under the data root, such as `trees/nyc.bin`.
///
/// The app answers from its disk cache or the network. A file the deploy does not have is `None`;
/// a file that exists but could not be fetched raises an error.
#[uniffi::export(with_foreign)]
pub trait DataFiles: Send + Sync {
    /// The file's bytes, or `None` where the data has no such file.
    fn read(&self, path: String) -> Result<Option<Vec<u8>>, ScenicError>;
}

/// A region's extent in degrees.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct RegionBounds {
    /// The southern edge.
    pub south: f64,
    /// The western edge.
    pub west: f64,
    /// The northern edge.
    pub north: f64,
    /// The eastern edge.
    pub east: f64,
}

/// One region as `shared/fixtures/cities.json` lists it: where it is and the overlays it offers.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RegionInfo {
    /// The id the web and the data use, such as `nyc`.
    pub id: String,
    /// The region's extent.
    pub bounds: RegionBounds,
    /// The overlay ids it offers, such as `genus` or `scaffolding`.
    pub overlays: Vec<String>,
    /// Its IANA time zone (`timeZone`), such as `America/New_York`, whose local day the pollen
    /// and the tree cover fade are drawn for; empty reads as UTC.
    #[uniffi(default = "")]
    pub time_zone: String,
    /// Whether its trees keep their leaves all year, so the tree cover never fades.
    #[uniffi(default = false)]
    pub evergreen: bool,
    /// Where the sun is seen from for shade (`center`); the bounds' middle when left out.
    #[uniffi(default)]
    pub center: Option<LatLng>,
    /// The region's cap on a pier wait (`maxFerryWaitSeconds`), when it sets one.
    #[uniffi(default)]
    pub max_ferry_wait_seconds: Option<f64>,
    /// The region's cap on a platform wait (`maxTransitWaitSeconds`), when it sets one.
    #[uniffi(default)]
    pub max_transit_wait_seconds: Option<f64>,
}

// Each style source and the overlay it belongs to, which a region offers or not. Walks are the
// device's own, so every region offers them, as the web does.
const SOURCE_OVERLAYS: &[(&str, &str)] = &[
    ("genus", "genus"),
    ("tree-dots", "genus"),
    ("pollen", "pollen"),
    ("commercial", "commercial"),
    ("tree-cover-pyramid", "treecover"),
    ("tree-cover", "treecover"),
    ("walks-heat", WALKS),
    ("landmarks", "landmarks"),
    ("art", "art"),
    ("legacy", "legacy"),
    ("subway", "subway"),
    ("subway-stations", "subway"),
    ("ferries", "ferries"),
    ("historic", "historic"),
    ("sheds", "scaffolding"),
];

/// The overlay a style source belongs to, or `None` for a source no overlay draws.
fn overlay_of(source: &str) -> Option<&'static str> {
    SOURCE_OVERLAYS
        .iter()
        .find(|(known, _)| *known == source)
        .map(|(_, overlay)| *overlay)
}

/// The style source ids that show the overlay `overlay` (an id from `cities.json`, such as
/// `treecover`), in the style's order; empty for an overlay the map doesn't know.
#[uniffi::export]
pub fn overlay_sources(overlay: String) -> Vec<String> {
    SOURCE_OVERLAYS
        .iter()
        .filter(|(_, owner)| *owner == overlay)
        .map(|(source, _)| (*source).to_owned())
        .collect()
}

const WALKS: &str = "walks";

fn offers(region: &RegionInfo, overlay: &str) -> bool {
    overlay == WALKS || region.overlays.iter().any(|id| id == overlay)
}

/// A data file decoded once and shared: a value tile's RGBA pixels, or `None` where the deploy
/// has no such file.
pub(crate) type Decoded = Option<Arc<Vec<u8>>>;

type KeptGraph = Option<Arc<Graph>>;

/// The overlays: tiles and features drawn from the data files the app's [`DataFiles`] reads.
///
/// Calls may come from several threads at once, as MapLibre asks for tiles in parallel; decoded
/// data files are kept and shared between them and between overlays.
#[derive(uniffi::Object)]
pub struct Overlays {
    files: Arc<dyn DataFiles>,
    regions: Vec<RegionInfo>,
    manifest: Vec<u8>,
    epoch_ms: Mutex<i64>,
    // The genera the genus wash shows, bit `id` per genus.
    genus_enabled: Mutex<u16>,
    genus_plain: AtomicBool,
    decoded: Mutex<VecDeque<(String, Decoded)>>,
    graphs: Mutex<VecDeque<(String, KeptGraph)>>,
    pollen: pollen::PollenState,
    street_data: street_data::StreetData,
    sheds: sheds::ShedState,
    walk_layers: walks::WalkLayers,
    // The store's counts of adopted unit maps and feed pointers (always 0 over other files), and
    // the counts the kept graphs, tiles and feeds were read under.
    pub(crate) data_versions: Box<dyn Fn() -> DataVersions + Send + Sync>,
    units_seen: AtomicU64,
    feeds_seen: AtomicU64,
}

/// How many unit maps and feed pointers the store has adopted.
#[derive(Clone, Copy, Default)]
pub(crate) struct DataVersions {
    /// Unit maps adopted.
    pub(crate) units: u64,
    /// Feed pointers adopted.
    pub(crate) feeds: u64,
}

impl Overlays {
    /// The boxes of the regions that offer `overlay`.
    fn bounds_offering(&self, overlay: &str) -> Vec<[f64; 4]> {
        self.regions
            .iter()
            .filter(|region| offers(region, overlay))
            .map(|RegionInfo { bounds, .. }| [bounds.south, bounds.west, bounds.north, bounds.east])
            .collect()
    }

    /// The first region offering `overlay` that `tile` overlaps, whose data a tile reads.
    pub(crate) fn region_at(&self, tile: TileId, overlay: &str) -> Option<&RegionInfo> {
        self.regions.iter().find(|region| {
            let RegionBounds {
                south,
                west,
                north,
                east,
            } = region.bounds;
            offers(region, overlay) && tile_overlaps(tile, &[[south, west, north, east]])
        })
    }

    /// Whether the region `region` offers `overlay`.
    fn region_offers(&self, region: &str, overlay: &str) -> bool {
        self.regions
            .iter()
            .any(|info| info.id == region && offers(info, overlay))
    }

    /// The value tile at `path` (a WebP under the data root) decoded to RGBA, kept for the next
    /// tile that reads it.
    pub(crate) fn decoded(&self, path: &str) -> Result<Decoded, ScenicError> {
        self.forget_moved_units();
        let kept = {
            let mut decoded = self.decoded.lock().unwrap_or_else(PoisonError::into_inner);
            let index = decoded.iter().position(|(kept, _)| kept == path);
            index.and_then(|index| decoded.remove(index)).map(|entry| {
                let pixels = entry.1.clone();
                decoded.push_back(entry);
                pixels
            })
        };
        if let Some(pixels) = kept {
            Ok(pixels)
        } else {
            let pixels = match self.files.read(path.to_owned())? {
                Some(bytes) => Some(Arc::new(decode_webp(&bytes)?)),
                None => None,
            };
            let mut decoded = self.decoded.lock().unwrap_or_else(PoisonError::into_inner);
            decoded.push_back((path.to_owned(), pixels.clone()));
            while decoded.len() > DECODED_LIMIT {
                decoded.pop_front();
            }
            Ok(pixels)
        }
    }

    /// Forgets the feeds read under an older feed pointer, so the next read takes the current
    /// ones; returns the pointer count, which a read must still see before it keeps its result.
    fn forget_moved_feeds(&self) -> u64 {
        let version = (self.data_versions)().feeds;
        if self.feeds_seen.swap(version, Ordering::SeqCst) != version {
            self.sheds.forget();
            self.pollen.forget_feeds();
        }
        version
    }

    /// Whether no feed pointer was adopted since `version`; checked under the cache's lock that
    /// [`Overlays::forget_moved_feeds`] clears, so a read of an older file is never kept.
    fn feeds_current(&self, version: u64) -> bool {
        (self.data_versions)().feeds == version
    }

    /// Forgets the graphs and tiles read under an older unit map.
    fn forget_moved_units(&self) -> u64 {
        let version = (self.data_versions)().units;
        if self.units_seen.swap(version, Ordering::SeqCst) != version {
            self.graphs
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clear();
            self.decoded
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clear();
        }
        version
    }

    /// The instant time-dependent overlays draw at, in milliseconds since the epoch; 0 until set.
    pub(crate) fn epoch_ms(&self) -> i64 {
        *self.epoch_ms.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// A region's routing graph (`routing/<region>.bin`), or `None` where the deploy has none;
    /// the two most recently asked for under the unit map in force stay decoded.
    ///
    /// Its identity comes from `routing/<region>.version.json` as the web reads it, empty where
    /// that file is missing or unreadable, which matches no shed or walk file; a graph whose
    /// identity file could not be fetched is not kept, so the next ask reads it again.
    pub(crate) fn graph(&self, region: &str) -> Result<KeptGraph, ScenicError> {
        let units = self.forget_moved_units();
        // Held while loading, so two tiles asking at once decode the graph once.
        let mut graphs = self.graphs.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(index) = graphs.iter().position(|(id, _)| id == region) {
            let entry = graphs.remove(index).expect("a kept graph");
            let graph = entry.1.clone();
            graphs.push_back(entry);
            Ok(graph)
        } else {
            let (graph, identified) = match self.files.read(format!("routing/{region}.bin"))? {
                Some(bytes) => {
                    let identity = self.graph_identity(region);
                    let identified = identity.is_some();
                    let graph = Graph::decode(bytes, identity.unwrap_or_default())?;
                    (Some(Arc::new(graph)), identified)
                }
                None => (None, true),
            };
            // One whose identity couldn't be read is decoded again on the next ask.
            if identified && (self.data_versions)().units == units {
                graphs.push_back((region.to_owned(), graph.clone()));
                while graphs.len() > GRAPH_LIMIT {
                    graphs.pop_front();
                }
            }
            Ok(graph)
        }
    }

    /// The identity `routing/<region>.version.json` gives, empty where it is absent; None when it
    /// could not be read, such as offline with it not stored.
    fn graph_identity(&self, region: &str) -> Option<GraphIdentity> {
        let bytes = self
            .files
            .read(format!("routing/{region}.version.json"))
            .ok()?;
        let version: serde_json::Value = bytes
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default();
        let field = |key: &str| version[key].as_str().unwrap_or_default().to_owned();
        Some(GraphIdentity {
            hash: field("hash"),
            key_hash: field("keyHash"),
        })
    }
}

#[uniffi::export]
impl Overlays {
    /// Serves overlays from `files` in `regions` (straight from `cities.json`), with `manifest`
    /// the bundled `tree-cover-manifest.json`.
    #[uniffi::constructor]
    pub fn new(files: Arc<dyn DataFiles>, regions: Vec<RegionInfo>, manifest: Vec<u8>) -> Self {
        Self {
            files,
            regions,
            manifest,
            epoch_ms: Mutex::new(0),
            genus_enabled: Mutex::new(scenic_core::ALL_GENERA),
            genus_plain: AtomicBool::new(false),
            decoded: Mutex::new(VecDeque::new()),
            graphs: Mutex::new(VecDeque::new()),
            pollen: pollen::PollenState::default(),
            street_data: street_data::StreetData::new(),
            sheds: sheds::ShedState::default(),
            walk_layers: walks::WalkLayers::default(),
            data_versions: Box::new(DataVersions::default),
            units_seen: AtomicU64::new(0),
            feeds_seen: AtomicU64::new(0),
        }
    }

    /// Whether `source` is a style source some overlay draws; the hooks log the rest.
    pub fn knows(&self, source: String) -> bool {
        overlay_of(&source).is_some()
    }

    /// Sets the instant, in milliseconds since the epoch, that pollen and the tree cover fade draw
    /// at.
    pub fn set_time(&self, epoch_ms: i64) {
        *self.epoch_ms.lock().unwrap_or_else(PoisonError::into_inner) = epoch_ms;
    }

    /// One tile of the style source `source` at tile zoom `z` (256 px tiles): an uncompressed PNG
    /// `256 * ratio` pixels square for a raster source, Mapbox Vector Tile bytes for a vector one.
    ///
    /// `None` is an empty tile: outside every region offering the source's overlay (no data file
    /// is read for it), nothing to draw there, or a source no overlay draws. `ratio` is the
    /// screen's pixel ratio, held to 1 or 2 as the web holds it.
    ///
    /// Vector tiles have their vertices held to the range MapLibre GL JS clamps to on load, which
    /// MapLibre Native does not.
    pub fn tile(
        &self,
        source: String,
        z: u32,
        x: u32,
        y: u32,
        dark: bool,
        ratio: u32,
    ) -> Result<Option<Vec<u8>>, ScenicError> {
        let vector = matches!(source.as_str(), "tree-dots" | "tree-cover" | "walks");
        let tile = self.encoded_tile(source, z, x, y, dark, ratio)?;
        Ok(if vector {
            tile.map(|bytes| clamp::clamp_vector_tile(&bytes))
        } else {
            tile
        })
    }

    // The tile as the core encodes it, byte for byte the web's.
    pub(crate) fn encoded_tile(
        &self,
        source: String,
        z: u32,
        x: u32,
        y: u32,
        dark: bool,
        ratio: u32,
    ) -> Result<Option<Vec<u8>>, ScenicError> {
        let Some(overlay) = overlay_of(&source) else {
            return Ok(None);
        };
        let tile = TileId { z, x, y };
        if z >= 32
            || x >> z != 0
            || y >> z != 0
            || !tile_overlaps(tile, &self.bounds_offering(overlay))
        {
            return Ok(None);
        }
        let ratio = ratio.clamp(1, 2);
        match source.as_str() {
            "pollen" => self.pollen_tile(tile, dark, ratio),
            "tree-cover-pyramid" => self.tree_cover_tile(tile, dark, ratio),
            "genus" => self.genus_tile(tile, dark, ratio),
            "commercial" => self.commercial_tile(tile, dark, ratio),
            "tree-dots" => self.tree_dots_tile(tile),
            "tree-cover" => self.tree_cover_lines_tile(tile),
            "walks-heat" => self.walks_heat_tile(tile, dark, ratio),
            _ => Ok(None),
        }
    }

    /// A GeoJSON source's features in one region, as FeatureCollection bytes, or `None` where
    /// the region does not offer the source's overlay or the source has nothing there.
    pub fn features(&self, source: String, region: String) -> Result<Option<Vec<u8>>, ScenicError> {
        let Some(overlay) = overlay_of(&source) else {
            return Ok(None);
        };
        if !self.region_offers(&region, overlay) {
            return Ok(None);
        }
        self.geojson_features(&source, &region)
    }
}

/// The repository's `shared/fixtures/<path>`, for tests.
#[cfg(test)]
pub(crate) fn fixture(path: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../shared/fixtures")
        .join(path)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    // Data files from a map of paths, counting reads.
    pub(crate) struct Files {
        pub(crate) found: Vec<(String, Vec<u8>)>,
        pub(crate) reads: Mutex<Vec<String>>,
    }

    impl DataFiles for Files {
        fn read(&self, path: String) -> Result<Option<Vec<u8>>, ScenicError> {
            let found = self
                .found
                .iter()
                .find(|(kept, _)| *kept == path)
                .map(|(_, bytes)| bytes.clone());
            self.reads
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(path);
            Ok(found)
        }
    }

    fn files(found: Vec<(&str, Vec<u8>)>) -> Arc<Files> {
        Arc::new(Files {
            found: found
                .into_iter()
                .map(|(path, bytes)| (path.to_owned(), bytes))
                .collect(),
            reads: Mutex::new(Vec::new()),
        })
    }

    pub(crate) fn regions() -> Vec<RegionInfo> {
        let cities: serde_json::Value =
            serde_json::from_slice(&std::fs::read(fixture("cities.json")).expect("cities.json"))
                .expect("JSON");
        cities["cities"]
            .as_array()
            .expect("cities")
            .iter()
            .map(|city| {
                let edge = |key: &str| city["bounds"][key].as_f64().expect("a bound");
                RegionInfo {
                    id: city["id"].as_str().expect("an id").to_owned(),
                    bounds: RegionBounds {
                        south: edge("south"),
                        west: edge("west"),
                        north: edge("north"),
                        east: edge("east"),
                    },
                    overlays: city["overlays"]
                        .as_array()
                        .expect("overlays")
                        .iter()
                        .map(|id| id.as_str().expect("an overlay").to_owned())
                        .collect(),
                    time_zone: city["timeZone"].as_str().expect("a zone").to_owned(),
                    evergreen: city["evergreen"].as_bool().expect("a flag"),
                    center: Some(LatLng {
                        lat: city["center"]["lat"].as_f64().expect("a center"),
                        lng: city["center"]["lng"].as_f64().expect("a center"),
                    }),
                    max_ferry_wait_seconds: city["maxFerryWaitSeconds"].as_f64(),
                    max_transit_wait_seconds: city["maxTransitWaitSeconds"].as_f64(),
                }
            })
            .collect()
    }

    #[test]
    fn every_style_source_but_the_basemap_and_the_route_shows_one_overlay() {
        let style: serde_json::Value = serde_json::from_slice(
            &std::fs::read(fixture("../basemap/light.json")).expect("light.json"),
        )
        .expect("JSON");
        let sources = style["sources"].as_object().expect("sources");
        // The basemap and the route line are drawn whatever the region offers.
        for source in sources
            .keys()
            .filter(|id| !["protomaps", "route"].contains(&id.as_str()))
        {
            let overlay = overlay_of(source).expect("an overlay");
            assert!(
                overlay_sources(overlay.to_owned()).contains(source),
                "{source}"
            );
            let owners = SOURCE_OVERLAYS
                .iter()
                .filter(|(known, _)| known == source)
                .count();
            assert_eq!(owners, 1, "{source}");
        }
        assert_eq!(
            overlay_sources("treecover".to_owned()),
            ["tree-cover-pyramid", "tree-cover"]
        );
        assert!(overlay_sources("nowhere".to_owned()).is_empty());
    }

    #[test]
    fn a_tile_is_empty_where_no_region_offers_its_overlay() {
        let files = files(Vec::new());
        let overlays = Overlays::new(files.clone(), regions(), Vec::new());
        // Neither San Francisco nor St. Louis offers commercial, so both are empty unasked.
        assert_eq!(
            overlays.tile("commercial".to_owned(), 14, 2617, 6333, false, 1),
            Ok(None)
        );
        assert_eq!(
            overlays.tile("commercial".to_owned(), 13, 2041, 3141, false, 1),
            Ok(None)
        );
        assert_eq!(
            overlays.tile("nonesuch".to_owned(), 15, 9651, 12311, false, 1),
            Ok(None)
        );
        assert_eq!(
            overlays.tile("genus".to_owned(), 40, 0, 0, false, 1),
            Ok(None)
        );
        assert!(files.reads.lock().expect("reads").is_empty());
        assert!(overlays.knows("sheds".to_owned()));
        assert!(!overlays.knows("nonesuch".to_owned()));
    }

    #[test]
    fn walks_are_known_and_empty_unread_until_set() {
        let files = files(Vec::new());
        let overlays = Overlays::new(files.clone(), regions(), Vec::new());
        assert!(overlays.knows("walks-heat".to_owned()));
        for z in [12, 15] {
            let (x, y) = (1206 << (z - 12), 1539 << (z - 12));
            assert_eq!(
                overlays.tile("walks-heat".to_owned(), z, x, y, false, 2),
                Ok(None)
            );
        }
        assert!(files.reads.lock().expect("reads").is_empty());
    }

    #[test]
    fn features_answer_only_where_the_region_offers_them() {
        let overlays = Overlays::new(files(Vec::new()), regions(), Vec::new());
        assert_eq!(
            overlays.features("sheds".to_owned(), "sf".to_owned()),
            Ok(None)
        );
        assert_eq!(
            overlays.features("sheds".to_owned(), "nyc".to_owned()),
            Ok(None)
        );
        assert_eq!(
            overlays.features("sheds".to_owned(), "nowhere".to_owned()),
            Ok(None)
        );
    }

    #[test]
    fn the_time_is_kept() {
        let overlays = Overlays::new(files(Vec::new()), regions(), Vec::new());
        assert_eq!(overlays.epoch_ms(), 0);
        overlays.set_time(1_795_809_146_000);
        assert_eq!(overlays.epoch_ms(), 1_795_809_146_000);
    }

    #[test]
    fn graphs_are_read_once_and_the_last_two_kept() {
        let files = files(vec![("routing/sf.bin", b"not a graph".to_vec())]);
        let overlays = Overlays::new(files.clone(), regions(), Vec::new());
        assert!(overlays.graph("nyc").expect("no graph").is_none());
        assert!(overlays.graph("nyc").expect("still none").is_none());
        assert!(matches!(
            overlays.graph("sf"),
            Err(ScenicError::Decode { .. })
        ));
        assert!(overlays.graph("stl").expect("no graph").is_none());
        assert!(overlays.graph("nyc").expect("kept").is_none());
        assert!(overlays.graph("la").expect("no graph").is_none());
        // stl is now the least recently asked for, so it goes.
        assert!(overlays.graph("stl").expect("no graph").is_none());
        let reads = files.reads.lock().expect("reads").clone();
        assert_eq!(
            reads,
            [
                "routing/nyc.bin",
                "routing/sf.bin",
                "routing/sf.version.json",
                "routing/stl.bin",
                "routing/la.bin",
                "routing/stl.bin"
            ]
        );
    }
}
