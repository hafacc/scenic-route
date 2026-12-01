//! What the apps' offline store keeps, for how long, and what it fetches to take a region offline:
//! the rules of the web's service worker (`web/src/sw/policy.ts` and `worker.ts`), its unit and
//! feed helpers (`web/src/data/units.ts`) and its storage caps (`web/src/settings/offline.ts`).
//!
//! Every rule here is a pure function of paths, hashes and byte counts; the store that applies
//! them (files, the ledger, the network) lives in the ffi crate.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::{DataIndex, DecodeError, unit_of};

pub use crate::sun::season_at;

/// Which cap a stored file counts against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StoreClass {
    /// Routing, search and the feeds: read once into memory, so their read times never move.
    Kept,
    /// Everything else, washes and the basemap included: evicted by last use.
    Viewed,
}

// Read once into memory, so their read times never move and LRU would evict them first.
const KEPT_DIRS: [&str; 7] = [
    "routing/",
    "addresses/",
    "search/",
    "sheds/",
    "ferry-schedule/",
    "transit-schedule/",
    "pollen/",
];

// Written by the daily and monthly jobs, found through the feed pointer.
const FEED_DIRS: [&str; 6] = [
    "sheds",
    "ferry-schedule",
    "transit-schedule",
    "addresses",
    "search",
    "pollen",
];

/// Kept for the folders of `KEPT_DIRS`, viewed for everything else.
pub fn store_class(path: &str) -> StoreClass {
    if KEPT_DIRS.iter().any(|dir| path.starts_with(dir)) {
        StoreClass::Kept
    } else {
        StoreClass::Viewed
    }
}

/// Whether a path is published through the feed pointer (`FEED_DIRS`).
pub fn is_feed(path: &str) -> bool {
    let head = path.split('/').next().unwrap_or_default();
    FEED_DIRS.contains(&head)
}

/// The region and bin of a display shade tile or a routing shade fraction.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShadeKey {
    /// The region id, such as `nyc`.
    pub region: String,
    /// The bin number.
    pub bin: u32,
}

fn bin_number(text: &str) -> Option<u32> {
    if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) {
        text.parse().ok()
    } else {
        None
    }
}

/// The region and bin of `tiles/shade/…`, `tiles/tree-shade/…` or `routing/shade/<r>/<bin>.bin`.
pub fn shade_key(path: &str) -> Option<ShadeKey> {
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        // At least five parts, which excludes `buckets.json`, sitting where a bin folder would.
        ["tiles", "shade" | "tree-shade", _, bin, _, ..] => bin_number(bin),
        ["routing", "shade", _, file] => file.strip_suffix(".bin").and_then(bin_number),
        _ => None,
    }
    .map(|bin| ShadeKey {
        region: parts[2].to_owned(),
        bin,
    })
}

/// `^routing/[^/]+\.bin$`.
pub fn is_graph(path: &str) -> bool {
    path.strip_prefix("routing/")
        .and_then(|rest| rest.strip_suffix(".bin"))
        .is_some_and(|name| !name.is_empty() && !name.contains('/'))
}

/// Whether a stored copy of `path` under `hash` is no longer what `units` names; never for a feed path.
pub fn outdated(path: &str, hash: &str, units: &DataIndex) -> bool {
    !is_feed(path) && units.units.get(&unit_of(path)).map(String::as_str) != Some(hash)
}

/// The feed pointer `live/feeds.json`: each feed unit's current hash.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct FeedPointer {
    /// Each feed unit's current hash.
    pub feeds: BTreeMap<String, String>,
    /// Each feed unit's hash before the last change.
    #[serde(default)]
    pub previous: BTreeMap<String, String>,
    /// The files of each feed unit.
    #[serde(default)]
    pub files: BTreeMap<String, Vec<String>>,
}

impl FeedPointer {
    /// Reads the pointer's JSON.
    pub fn parse(bytes: &[u8]) -> Result<Self, DecodeError> {
        serde_json::from_slice(bytes)
            .map_err(|error| DecodeError::Invalid(format!("feed pointer: {error}")))
    }

    /// The current hash of a feed unit.
    pub fn hash(&self, unit: &str) -> Option<&str> {
        self.feeds.get(unit).map(String::as_str)
    }
}

/// The stored feed copies `(path, hash)` a new feed pointer no longer names.
pub fn stale_feeds<'a>(
    stored: &[(&'a str, &'a str)],
    pointer: &FeedPointer,
) -> Vec<(&'a str, &'a str)> {
    stored
        .iter()
        .copied()
        .filter(|(path, hash)| is_feed(path) && !pointer.feeds.values().any(|named| named == hash))
        .collect()
}

/// A region's extent in degrees.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounds {
    /// The southern edge.
    pub south: f64,
    /// The western edge.
    pub west: f64,
    /// The northern edge.
    pub north: f64,
    /// The eastern edge.
    pub east: f64,
}

const BASEMAP_HOST: &str = "api.protomaps.com";

// `/tiles/v<N>/<z>/<x>/<y>.<ext>` as (version, z, x, y, extension).
fn basemap_tile(path: &str) -> Option<(u32, u32, u64, u64, &str)> {
    let rest = path.strip_prefix("/tiles/v")?;
    let parts: Vec<&str> = rest.split('/').collect();
    let [version, zoom, x, file] = parts.as_slice() else {
        return None;
    };
    let (y, extension) = file.split_once('.')?;
    let lowercase =
        !extension.is_empty() && extension.bytes().all(|byte| byte.is_ascii_lowercase());
    if !lowercase {
        return None;
    }
    Some((
        bin_number(version)?,
        bin_number(zoom)?,
        bin_number(x)?.into(),
        bin_number(y)?.into(),
        extension,
    ))
}

// Compared as boxes, so a low-zoom tile covering a region is kept for zooming in from.
fn covers_a_region(zoom: u32, x: u64, y: u64, regions: &[Bounds]) -> bool {
    let Some(span) = 1_u64.checked_shl(zoom) else {
        return false;
    };
    if x >= span || y >= span {
        return false;
    }
    let span = span as f64;
    let west = (x as f64 / span) * 360.0 - 180.0;
    let east = ((x + 1) as f64 / span) * 360.0 - 180.0;
    // Web Mercator: latitude is the inverse Gudermannian of the row, counted down from the north.
    let latitude = |row: f64| {
        libm::atan(libm::sinh(
            std::f64::consts::PI * (1.0 - (2.0 * row) / span),
        )) * 180.0
            / std::f64::consts::PI
    };
    let north = latitude(y as f64);
    let south = latitude((y + 1) as f64);
    regions.iter().any(|region| {
        west < region.east && east > region.west && south < region.north && north > region.south
    })
}

/// The store key of a Protomaps tile URL that overlaps a region, without its query; None for anything else.
pub fn basemap_key(url: &str, regions: &[Bounds]) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let (host, target) = rest.split_at(rest.find('/')?);
    if host != BASEMAP_HOST {
        return None;
    }
    let path = target.split(['?', '#']).next().unwrap_or_default();
    let (version, zoom, x, y, extension) = basemap_tile(path)?;
    covers_a_region(zoom, x, y, regions)
        .then(|| format!("basemap/v{version}/{zoom}/{x}/{y}.{extension}"))
}

const MB: u64 = 1024 * 1024;

/// The viewed class's cap for each coverage setting, `None` for no cap.
const COVERAGE: [(&str, Option<u64>); 4] = [
    ("recent", Some(250 * MB)),
    ("city", Some(500 * MB)),
    ("both", Some(1024 * MB)),
    ("unlimited", None),
];

/// The viewed cap for a coverage id: `Some(None)` for unlimited, `None` for an unknown id.
pub fn coverage_bytes(id: &str) -> Option<Option<u64>> {
    COVERAGE
        .iter()
        .find(|(option, _)| *option == id)
        .map(|(_, bytes)| *bytes)
}

/// The kept class's cap, which no setting changes.
pub const KEPT_CAP_BYTES: u64 = 128 * MB;

/// The coverage setting before the person picks one.
pub const DEFAULT_COVERAGE: &str = "both";

/// "1.2 GB", "340 MB", "under 1 MB"; None for zero.
pub fn format_bytes(bytes: u64) -> Option<String> {
    let gigabyte = (1024 * MB) as f64;
    if bytes as f64 >= 0.95 * gigabyte {
        Some(format!("{:.1} GB", bytes as f64 / gigabyte))
    } else if bytes >= MB {
        Some(format!("{} MB", (bytes as f64 / MB as f64).round()))
    } else if bytes > 0 {
        Some("under 1 MB".to_owned())
    } else {
        None
    }
}

/// A stored file as eviction sees it.
#[derive(Clone, Copy, Debug)]
pub struct Stored<'a> {
    /// The store key.
    pub key: &'a str,
    /// Its size.
    pub bytes: u64,
    /// A graph or a pinned path, never evicted and not counted against the cap.
    pub exempt: bool,
}

/// The keys to delete, oldest first, until `counted` bytes fit under `cap`; `oldest_first` excludes nothing.
pub fn evictions(oldest_first: &[Stored], counted: u64, cap: u64) -> Vec<String> {
    let mut counted = counted;
    let mut doomed = Vec::new();
    for stored in oldest_first.iter().filter(|stored| !stored.exempt) {
        if counted <= cap {
            break;
        }
        counted = counted.saturating_sub(stored.bytes);
        doomed.push(stored.key.to_owned());
    }
    doomed
}

#[derive(Deserialize)]
struct BinSeason {
    index: u32,
    season: u32,
}

/// A bin's season, from a bin table (`bins.json` or `buckets.json`: a list of `{index, season}`).
pub fn bin_season(table: &[u8], bin: u32) -> Option<u32> {
    let rows: Vec<BinSeason> = serde_json::from_slice(table).ok()?;
    rows.iter()
        .find(|row| row.index == bin)
        .map(|row| row.season)
}

/// The bins of `season` in a bin table, in its order.
pub fn season_bins(table: &[u8], season: u32) -> Vec<u32> {
    let rows: Vec<BinSeason> = serde_json::from_slice(table).unwrap_or_default();
    rows.iter()
        .filter(|row| row.season == season)
        .map(|row| row.index)
        .collect()
}

/// How many slots a region's pollen rows come in, one a month.
const POLLEN_SLOTS: u32 = 12;

/// Every path "Download this region" fetches, in fetch order (graph first).
///
/// `layers` are the overlay ids the region offers (`RegionInfo::overlays`); `season_bins` are the
/// routing shade bins of today's season. A path the deploy does not publish is the caller's to skip.
pub fn download_list(
    region: &str,
    layers: &[String],
    has_sheds: bool,
    season_bins: &[u32],
) -> Vec<String> {
    let offers = |layer: &str| layers.iter().any(|offered| offered == layer);
    let mut paths = vec![
        format!("routing/{region}.bin"),
        format!("routing/{region}.version.json"),
        format!("search/{region}.bin.gz"),
        format!("addresses/{region}.bin.gz"),
        format!("transit-schedule/{region}.bin"),
        format!("transit-schedule/{region}-past.bin"),
    ];
    if offers("ferries") {
        paths.push(format!("ferry-schedule/{region}.bin"));
        paths.push(format!("ferry-schedule/{region}-past.bin"));
    }
    if has_sheds {
        paths.push(format!("sheds/{region}/sheds.tsv"));
    }
    if offers("pollen") {
        paths.push(format!("pollen/{region}.json"));
        paths.push(format!("routing/pollen/{region}/index.json"));
        paths
            .extend((0..POLLEN_SLOTS).map(|slot| format!("routing/pollen/{region}/{slot}.bin.gz")));
    }
    if offers("shade") {
        paths.push(format!("routing/shade/{region}/bins.json"));
        paths.extend(
            season_bins
                .iter()
                .map(|bin| format!("routing/shade/{region}/{bin}.bin")),
        );
    }
    if offers("treecover") {
        paths.push(format!("routing/{region}.canopy.bin"));
    }
    for (layer, folder) in [
        ("landmarks", "landmarks"),
        ("art", "art"),
        ("subway", "subway"),
        ("historic", "historic"),
        ("legacy", "legacy"),
        ("ferries", "ferries"),
        ("commercial", "commercial-lines"),
    ] {
        if offers(layer) {
            paths.push(format!("{folder}/{region}.bin"));
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    // Not ported from web/src/sw/policy.test.ts, by the web's case number:
    // 1, 6, 7, 8, 15, 25: the shell and its pages have no native counterpart.
    // 9, 20, 24: other hosts never reach the store.
    // 10, 11: the store is asked by path, not by URL.
    // 19, 21: the wind forecast keeps its platform reader.
    // 30: no copies from before the data moved off the site exist on a phone.
    // 33, 34: the Cache API's sweep mechanics.
    // 35 to 44, 47: worker scripts and their stall timers; the pointer's network rules (5, 45,
    // 46, 48) are the ffi store's tests.

    fn units(pairs: &[(&str, &str)]) -> DataIndex {
        DataIndex {
            base: "https://data.scenic.hafa.cc/".to_owned(),
            units: pairs
                .iter()
                .map(|(unit, hash)| ((*unit).to_owned(), (*hash).to_owned()))
                .collect(),
        }
    }

    #[test]
    fn routing_is_its_own_store_so_a_shade_binge_cannot_evict_the_graph() {
        assert_eq!(store_class("routing/nyc.bin"), StoreClass::Kept);
        assert_eq!(store_class("routing/shade/nyc/12.bin"), StoreClass::Kept);
        assert_eq!(store_class("routing/nyc.canopy.bin"), StoreClass::Kept);
    }

    #[test]
    fn the_search_files_and_the_feeds_are_kept_with_the_graph_not_with_the_evictable_tiles() {
        for path in [
            "addresses/nyc.bin.gz",
            "search/nyc.bin.gz",
            "sheds/nyc/sheds.tsv",
            "ferry-schedule/nyc.bin",
            "transit-schedule/stl.bin",
            "pollen/nyc.json",
        ] {
            assert_eq!(store_class(path), StoreClass::Kept, "{path}");
        }
    }

    #[test]
    fn data_the_worker_has_never_heard_of_still_lands_in_the_overlay_store() {
        assert_eq!(store_class("some-future-layer/nyc.bin"), StoreClass::Viewed);
        assert_eq!(
            store_class("tiles/tree-cover/sf/12/655/1583.webp"),
            StoreClass::Viewed
        );
    }

    #[test]
    fn the_three_shade_shapes_give_up_their_city_and_bin() {
        let key = |region: &str, bin| {
            Some(ShadeKey {
                region: region.to_owned(),
                bin,
            })
        };
        assert_eq!(
            shade_key("tiles/shade/nyc/12/16/19301/24650.webp"),
            key("nyc", 12)
        );
        assert_eq!(
            shade_key("tiles/tree-shade/sf/7/14/2620/6333.webp"),
            key("sf", 7)
        );
        assert_eq!(shade_key("routing/shade/nyc/57.bin"), key("nyc", 57));
    }

    #[test]
    fn the_bin_manifests_are_not_themselves_bins() {
        assert_eq!(shade_key("tiles/shade/nyc/buckets.json"), None);
        assert_eq!(shade_key("routing/shade/nyc/bins.json"), None);
    }

    #[test]
    fn nothing_else_claims_to_be_shade() {
        for path in [
            "tiles/canopy/14/4825/6162.webp",
            "routing/nyc.bin",
            "casters/5232/6162.bin",
        ] {
            assert_eq!(shade_key(path), None, "{path}");
        }
    }

    #[test]
    fn a_city_graph_is_recognizable_so_eviction_can_leave_it_alone() {
        assert!(is_graph("routing/nyc.bin"));
        assert!(is_graph("routing/sf.bin"));
        assert!(is_graph("routing/nyc.stranded.bin"));
        assert!(is_graph("routing/nyc.canopy.bin"));
        assert!(!is_graph("routing/shade/nyc/12.bin"));
        assert!(!is_graph("casters/5232/6162.bin"));
        assert!(!is_graph("routing/.bin"));
    }

    const REGIONS: [Bounds; 2] = [
        Bounds {
            west: -74.2555,
            south: 40.4968,
            east: -73.6995,
            north: 40.9155,
        },
        Bounds {
            west: -122.5141,
            south: 37.6655,
            east: -122.114,
            north: 37.9059,
        },
    ];

    #[test]
    fn a_basemap_tile_over_a_city_is_cached_under_a_key_without_its_api_key() {
        assert_eq!(
            basemap_key(
                "https://api.protomaps.com/tiles/v4/15/9649/12315.mvt?key=abc123",
                &REGIONS
            )
            .as_deref(),
            Some("basemap/v4/15/9649/12315.mvt")
        );
    }

    #[test]
    fn a_basemap_tile_somewhere_else_is_not_cached_at_all() {
        for tile in ["15/17000/11000", "15/5000/12000", "15/9649/12000"] {
            let url = format!("https://api.protomaps.com/tiles/v4/{tile}.mvt?key=abc123");
            assert_eq!(basemap_key(&url, &REGIONS), None, "{tile}");
        }
    }

    #[test]
    fn a_low_zoom_tile_that_merely_covers_a_city_is_kept() {
        let key = |tile: &str| basemap_key(&format!("https://api.protomaps.com/{tile}"), &REGIONS);
        assert!(key("tiles/v4/0/0/0.mvt").is_some());
        assert!(key("tiles/v4/4/4/6.mvt").is_some());
        assert!(key("tiles/v4/4/8/6.mvt").is_none());
    }

    #[test]
    fn nothing_else_on_that_host_is_a_tile() {
        for path in [
            "tiles/v4.json",
            "tiles/v4/15/9649/12315.mvt/extra",
            "tiles/v4/4/16/6.mvt",
        ] {
            let url = format!("https://api.protomaps.com/{path}");
            assert_eq!(basemap_key(&url, &REGIONS), None, "{path}");
        }
        assert_eq!(
            basemap_key("https://example.com/tiles/v4/0/0/0.mvt", &REGIONS),
            None
        );
    }

    #[test]
    fn one_city_s_graph_and_one_shade_bin_are_units_apart_from_the_rest() {
        // The rows crates/core/src/data.rs does not already cover.
        for (path, unit) in [
            ("tiles/elevation/sf/11/327/791.webp", "tiles/elevation/sf"),
            ("trees/nyc.bin", "trees/nyc.bin"),
            ("sheds/nyc/sheds.tsv", "sheds/nyc"),
            ("pollen/nyc.json", "pollen/nyc.json"),
            (
                "tiles/pollen-field/2/14/4825/6162.webp",
                "tiles/pollen-field/2",
            ),
            ("routing/pollen/nyc/7.bin.gz", "routing/pollen/nyc"),
            ("routing/pollen/nyc/index.json", "routing/pollen/nyc"),
        ] {
            assert_eq!(unit_of(path), unit, "{path}");
        }
        assert!(is_feed("pollen/nyc.json"));
        assert!(!is_feed("routing/pollen/nyc/7.bin.gz"));
    }

    const UNITS: [(&str, &str); 4] = [
        ("routing/nyc.bin", "aaaa"),
        ("routing/sf.bin", "bbbb"),
        ("tiles/shade/nyc/12", "cccc"),
        ("casters/5232", "dddd"),
    ];

    #[test]
    fn a_deploy_keeps_what_it_didn_t_change() {
        let units = units(&UNITS);
        for (hash, path) in [
            ("aaaa", "routing/nyc.bin"),
            ("cccc", "tiles/shade/nyc/12/16/19301/24650.webp"),
            ("dddd", "casters/5232/6162.bin"),
        ] {
            assert!(!outdated(path, hash, &units), "{path}");
        }
    }

    #[test]
    fn a_deploy_drops_what_it_changed_or_no_longer_serves() {
        let units = units(&UNITS);
        assert!(outdated("routing/sf.bin", "eeee", &units));
        assert!(outdated("routing/shade/nyc/3.bin", "ffff", &units));
    }

    #[test]
    fn feeds_the_pointer_the_basemap_and_the_worker_s_markers_outlive_a_deploy() {
        // Only the feeds reach `outdated`; the pointers and the basemap are never swept.
        let empty = units(&[]);
        assert!(!outdated("sheds/nyc/sheds.tsv", "1111", &empty));
        assert!(!outdated("search/nyc.bin.gz", "2222", &empty));
    }

    #[test]
    fn a_unit_hash_is_the_map_s_own_key_never_an_inherited_property() {
        assert!(outdated("toString", "x", &units(&[])));
    }

    #[test]
    fn a_changed_pointer_drops_the_feed_copies_it_no_longer_names() {
        let pointer = FeedPointer::parse(
            br#"{"feeds":{"sheds/nyc":"new1","search/nyc.bin.gz":"keep"},"previous":{}}"#,
        )
        .expect("a feed pointer");
        let stored = [
            ("sheds/nyc/sheds.tsv", "old1"),
            ("sheds/nyc/sheds.tsv", "new1"),
            ("search/nyc.bin.gz", "keep"),
            ("routing/nyc.bin", "aaaa"),
        ];
        assert_eq!(
            stale_feeds(&stored, &pointer),
            vec![("sheds/nyc/sheds.tsv", "old1")]
        );
        assert_eq!(pointer.hash("sheds/nyc"), Some("new1"));
    }

    #[test]
    fn eviction_skips_exempt_entries_and_stops_under_the_cap() {
        let stored = [
            Stored {
                key: "graph",
                bytes: 50,
                exempt: true,
            },
            Stored {
                key: "old",
                bytes: 10,
                exempt: false,
            },
            Stored {
                key: "middle",
                bytes: 10,
                exempt: false,
            },
            Stored {
                key: "new",
                bytes: 10,
                exempt: false,
            },
        ];
        assert_eq!(evictions(&stored, 30, 15), vec!["old", "middle"]);
        assert_eq!(evictions(&stored, 30, 30), Vec::<String>::new());
    }

    #[test]
    fn bytes_read_as_the_settings_line_says_them() {
        assert_eq!(format_bytes(0), None);
        assert_eq!(format_bytes(1).as_deref(), Some("under 1 MB"));
        assert_eq!(format_bytes(MB - 1).as_deref(), Some("under 1 MB"));
        assert_eq!(format_bytes(MB).as_deref(), Some("1 MB"));
        assert_eq!(format_bytes(340 * MB + MB / 2).as_deref(), Some("341 MB"));
        let near_a_gigabyte = (0.95 * (1024 * MB) as f64).ceil() as u64;
        assert_eq!(format_bytes(near_a_gigabyte).as_deref(), Some("1.0 GB"));
        assert_eq!(format_bytes(near_a_gigabyte - 1).as_deref(), Some("973 MB"));
    }

    #[test]
    fn each_coverage_has_its_cap() {
        assert_eq!(coverage_bytes("recent"), Some(Some(262_144_000)));
        assert_eq!(coverage_bytes("city"), Some(Some(524_288_000)));
        assert_eq!(coverage_bytes("both"), Some(Some(1_073_741_824)));
        assert_eq!(coverage_bytes("unlimited"), Some(None));
        assert_eq!(coverage_bytes("everything"), None);
        assert_eq!(coverage_bytes(DEFAULT_COVERAGE), Some(Some(1_073_741_824)));
    }

    #[test]
    fn a_bin_table_names_each_bin_s_season() {
        let table = br#"[{"index":0,"season":0},{"index":1,"season":3},{"index":2,"season":3}]"#;
        assert_eq!(bin_season(table, 1), Some(3));
        assert_eq!(bin_season(table, 9), None);
        assert_eq!(bin_season(b"not json", 1), None);
        assert_eq!(season_bins(table, 3), vec![1, 2]);
    }

    fn layers(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| (*id).to_owned()).collect()
    }

    #[test]
    fn new_york_downloads_its_sheds_ferries_and_twelve_pollen_slots() {
        let offered = layers(&[
            "canopy",
            "genus",
            "pollen",
            "landmarks",
            "art",
            "ferries",
            "subway",
            "highways",
            "industrial",
            "historic",
            "legacy",
            "commercial",
            "shade",
            "treecover",
            "scaffolding",
        ]);
        let paths = download_list("nyc", &offered, true, &[4, 5]);
        assert_eq!(paths[0], "routing/nyc.bin");
        for path in [
            "sheds/nyc/sheds.tsv",
            "ferry-schedule/nyc.bin",
            "ferry-schedule/nyc-past.bin",
            "ferries/nyc.bin",
            "commercial-lines/nyc.bin",
            "routing/shade/nyc/bins.json",
            "routing/shade/nyc/4.bin",
            "routing/shade/nyc/5.bin",
            "routing/nyc.canopy.bin",
        ] {
            assert!(paths.iter().any(|listed| listed == path), "{path}");
        }
        let slots = paths
            .iter()
            .filter(|path| path.starts_with("routing/pollen/nyc/") && path.ends_with(".bin.gz"))
            .count();
        assert_eq!(slots, 12);
        assert_eq!(paths.len(), 34);
    }

    #[test]
    fn st_louis_downloads_no_sheds_and_no_ferries() {
        let offered = layers(&[
            "canopy",
            "genus",
            "pollen",
            "elevation",
            "landmarks",
            "art",
            "subway",
            "historic",
            "shade",
            "treecover",
            "highways",
        ]);
        let paths = download_list("stl", &offered, false, &[2]);
        assert!(
            paths
                .iter()
                .all(|path| !path.starts_with("sheds/") && !path.contains("ferr")),
            "{paths:?}"
        );
        assert!(!paths.iter().any(|path| path.starts_with("legacy/")));
        assert!(paths.iter().any(|path| path == "historic/stl.bin"));
    }
}
