//! The subway as the map's GeoJSON: lines in lanes, station markers, and the blocks of route
//! bullets the station layers name.
//!
//! A port of `decodeSubway` and `mergeStations` (`web/src/subway/format.ts`), of
//! `subwayLineFeatures` (`web/src/map/subway-lines.ts`), and of `stationMarkers`,
//! `stationFeatures` and the bullet drawing in `web/src/map/stations.ts`.

use std::collections::HashMap;

use crate::bytes::Reader;
use crate::error::{DecodeError, check_version};
use crate::lanes::{
    Densify, LaneOptions, RoutedPolyline, densify_lanes, lane_features, lane_ribbons, ribbon_sense,
};
use crate::line_colors::LineColors;
use crate::overlay_json::{
    FeatureCollection, METERS_PER_DEGREE_LAT, Property, js_hypot, shown_name,
};
use crate::polylines::{Grid, Polyline, read_names, read_polyline};
use crate::spline::spline_path;
use crate::wash::Theme;

const MAGIC: &str = "SBWY";
const FORMAT: u32 = 3;
const ROUTE_BYTES: usize = 16;
const LINE_BYTES: usize = 8;
const STATION_BYTES: usize = 20;

// Colors a line whose route the file doesn't name, and rings a station whose routes differ.
const NEUTRAL_COLOR: &str = "#334155";

// Wider than one trunk's two tracks, narrower than the ~80 m to a parallel avenue's line.
const TRUNK_CELL_M: f64 = 40.0;
// Under the ~700 m between stations, and ~5x the vertex spacing so a shift is a diagonal.
const LANE_BLEND_M: f64 = 250.0;
// About 25 steps to a blend, so each sideways step is a tenth of a pixel.
const STEP_M: f64 = LANE_BLEND_M / 25.0;
// The subway lanes' full zoom (`SUBWAY_LANES` in subway-lines.ts), where the spline is drawn.
const SUBWAY_LANES_FULL_ZOOM: u32 = 15;

// Muni files one corner per direction and per side of the street, never separate stops this close.
const SAME_PLACE_METERS: f64 = 60.0;
// Muni's Metro platform pairs are 76-93 m apart; the next same-named pair is 220 m.
const SAME_NAME_METERS: f64 = 160.0;
// Only trailing, so "Downtown Berkeley" keeps its name.
const DIRECTION_SUFFIXES: [&str; 10] = [
    "downtown",
    "downtn",
    "outbound",
    "outbd",
    "inbound",
    "inbd",
    "northbound",
    "southbound",
    "eastbound",
    "westbound",
];

/// The px a bullet's diameter is drawn at in a bullet image (the largest bullet, at ratio 1).
pub const BULLET_DIAMETER_PX: f64 = 16.0;
/// The white outline every bullet is stroked with, in px, centered on its edge.
pub const BULLET_OUTLINE_PX: f64 = 1.0;
/// The font weight of a bullet's letters.
pub const BULLET_FONT_WEIGHT: u16 = 700;
const BULLET_SMALL_DIAMETER_PX: f64 = 12.0;
const BULLET_GAP_PX: f64 = 1.5;
const BULLETS_PER_ROW: usize = 4;
const BULLET_TEXT_WIDTH: f64 = 0.82;
const BULLET_TEXT_SIZE: f64 = 0.78;
const BULLET_PAIR_TEXT_SIZE: f64 = 0.6;
const DIAMOND_TEXT_WIDTH: f64 = 0.58;
// Longer names are words, so the color carries the route.
const BULLET_MAX_TEXT_CHARS: usize = 2;
// Overlay name size and the gap between a marker and its name, in px (web/src/map/names.ts).
const NAME_SIZE: f64 = 11.0;
const NAME_GAP_PX: f64 = 3.0;

// A string's length as JavaScript counts it, in UTF-16 units.
fn js_length(text: &str) -> usize {
    text.encode_utf16().count()
}

/// One route of a feed.
#[derive(Clone, Debug, PartialEq)]
struct Route {
    color: String,
    text_color: String,
    short_name: String,
}

#[derive(Clone, Debug, PartialEq)]
struct Station {
    lng: f64,
    lat: f64,
    name: String,
    // Bit i set means route i calls here.
    routes: u32,
    // The station's complex in the agency's transfers.txt; 0 where the feed publishes none.
    complex: u32,
}

/// A decoded SBWY subway blob (`subway/<region>.bin`): routes, their line shapes and stations.
#[derive(Clone, Debug, PartialEq)]
pub struct Subway {
    routes: Vec<Route>,
    lines: Vec<(Polyline, usize)>,
    stations: Vec<Station>,
}

fn hex(bytes: &[u8]) -> String {
    format!("#{:02x}{:02x}{:02x}", bytes[0], bytes[1], bytes[2])
}

impl Subway {
    /// The drawn shapes of the route a ride names: by short name and color, else by short name
    /// alone, since the blob has no route ids (`trackShapes` in `web/src/subway/tracks.ts`).
    pub(crate) fn track_shapes(&self, short_name: &str, color: &str) -> Vec<&Polyline> {
        for exact in [true, false] {
            let wanted: Vec<usize> = self
                .routes
                .iter()
                .enumerate()
                .filter(|(_, route)| {
                    route.short_name == short_name
                        && (!exact || route.color.eq_ignore_ascii_case(color))
                })
                .map(|(index, _)| index)
                .collect();
            if !wanted.is_empty() {
                return self
                    .lines
                    .iter()
                    .filter(|(_, route)| wanted.contains(route))
                    .map(|(line, _)| line)
                    .collect();
            }
        }
        Vec::new()
    }

    /// Decodes an SBWY v3 blob.
    pub fn decode(bytes: &[u8]) -> Result<Self, DecodeError> {
        let reader = Reader::new(bytes, "SBWY subway");
        reader.magic(0, MAGIC)?;
        check_version(MAGIC, u32::from(reader.u16(4)?), FORMAT)?;
        let header_bytes = usize::from(reader.u16(6)?);
        let route_count = reader.usize(8)?;
        let line_count = reader.usize(12)?;
        let grid = Grid::read(&reader)?;
        let station_count = reader.usize(40)?;
        let geometry_offset = reader.usize(44)?;
        let names = read_names(&reader, reader.usize(52)?)?;
        let name = |index: usize| names.get(index).cloned().unwrap_or_default();

        let mut routes = Vec::with_capacity(route_count.min(bytes.len() / ROUTE_BYTES));
        for route in 0..route_count {
            let record = header_bytes + route * ROUTE_BYTES;
            let colors = reader.slice(record, 6)?;
            routes.push(Route {
                color: hex(&colors[..3]),
                text_color: hex(&colors[3..]),
                short_name: name(usize::from(reader.u16(record + 6)?)),
            });
        }

        let line_table = header_bytes + route_count * ROUTE_BYTES;
        let mut lines = Vec::with_capacity(line_count.min(bytes.len() / LINE_BYTES));
        for line in 0..line_count {
            let record = line_table + line * LINE_BYTES;
            let mut cursor = geometry_offset + reader.usize(record)?;
            let vertices = usize::from(reader.u16(record + 4)?);
            let polyline = read_polyline(&reader, &mut cursor, vertices, grid)?;
            lines.push((polyline, usize::from(reader.u16(record + 6)?)));
        }

        let station_table = line_table + line_count * LINE_BYTES;
        let mut stations = Vec::with_capacity(station_count.min(bytes.len() / STATION_BYTES));
        for station in 0..station_count {
            let record = station_table + station * STATION_BYTES;
            let quantized =
                |at: usize| -> Result<f64, DecodeError> { Ok(f64::from(reader.u32(at)? as i32)) };
            stations.push(Station {
                lng: grid.origin_lng + quantized(record)? * grid.scale,
                lat: grid.origin_lat + quantized(record + 4)? * grid.scale,
                name: name(reader.usize(record + 8)?),
                routes: reader.u32(record + 12)?,
                complex: reader.u32(record + 16)?,
            });
        }
        Ok(Self {
            routes,
            lines,
            stations,
        })
    }
}

// The routes calling at a station, in file order (each agency's route_sort_order).
fn route_indices(routes: u32) -> Vec<usize> {
    (0..32).filter(|bit| routes & (1 << bit) != 0).collect()
}

// JavaScript's `\s`, which is also what `trim` removes.
fn is_js_space(character: char) -> bool {
    matches!(
        character,
        '\t' | '\n' | '\u{b}' | '\u{c}' | '\r' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

// A name without a trailing direction, its spaces collapsed: the artifact holds both
// "Market St & 5th St" and "Market St & 5th  St".
fn canonical_name(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    let mut kept = name;
    for suffix in DIRECTION_SUFFIXES {
        if lower.ends_with(suffix) {
            let before = &name[..name.len() - suffix.len()];
            let stem =
                before.trim_end_matches(|character| is_js_space(character) || character == '/');
            if stem.len() < before.len() {
                kept = stem;
            }
            break;
        }
    }
    let mut collapsed = String::with_capacity(kept.len());
    let mut in_space = false;
    for character in kept.chars() {
        if is_js_space(character) {
            if !in_space {
                collapsed.push(' ');
            }
            in_space = true;
        } else {
            collapsed.push(character);
            in_space = false;
        }
    }
    collapsed.trim_matches(is_js_space).to_owned()
}

// One place per station: NYC's complexes and SF's per-curb stops merged. The name comes from the
// record serving the most routes (the station, not the curb), then the shorter.
fn merge_stations(stations: &[Station]) -> Vec<Station> {
    let mid_lat = stations
        .get(stations.len() / 2)
        .map_or(0.0, |station| station.lat);
    let lng_meters = METERS_PER_DEGREE_LAT * (mid_lat * std::f64::consts::PI / 180.0).cos();
    let canonical: Vec<String> = stations
        .iter()
        .map(|station| canonical_name(&station.name))
        .collect();

    let mut parent: Vec<usize> = (0..stations.len()).collect();
    fn find(parent: &mut [usize], index: usize) -> usize {
        let mut root = index;
        while parent[root] != root {
            root = parent[root];
        }
        let mut step = index;
        while parent[step] != root {
            let next = parent[step];
            parent[step] = root;
            step = next;
        }
        root
    }
    for left in 0..stations.len() {
        for right in left + 1..stations.len() {
            let apart = js_hypot(
                (stations[left].lng - stations[right].lng) * lng_meters,
                (stations[left].lat - stations[right].lat) * METERS_PER_DEGREE_LAT,
            );
            // Transfers only veto a geometric match: as a trigger they would merge Times Sq with
            // 42 St-Port Authority, 386 m away.
            let same_name = apart < SAME_PLACE_METERS
                || (apart < SAME_NAME_METERS && canonical[left] == canonical[right]);
            let answered = stations[left].complex != 0 && stations[right].complex != 0;
            if same_name && (!answered || stations[left].complex == stations[right].complex) {
                // The lower index wins the root, so a group's root is its earliest member.
                let roots = [find(&mut parent, left), find(&mut parent, right)];
                parent[roots[0].max(roots[1])] = roots[0].min(roots[1]);
            }
        }
    }

    let mut group_of: HashMap<usize, usize> = HashMap::new();
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for station in 0..stations.len() {
        let root = find(&mut parent, station);
        let group = *group_of.entry(root).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[group].push(station);
    }

    groups
        .into_iter()
        .map(|members| {
            let mut routes = 0;
            let mut lng = 0.0;
            let mut lat = 0.0;
            for &member in &members {
                routes |= stations[member].routes;
                lng += stations[member].lng;
                lat += stations[member].lat;
            }
            let mut best = members[0];
            for &member in &members[1..] {
                let gained = i64::from(stations[member].routes.count_ones())
                    - i64::from(stations[best].routes.count_ones());
                let shorter =
                    js_length(&canonical[member]) as i64 - js_length(&canonical[best]) as i64;
                if gained > 0 || (gained == 0 && shorter < 0) {
                    best = member;
                }
            }
            Station {
                lng: lng / members.len() as f64,
                lat: lat / members.len() as f64,
                name: canonical[best].clone(),
                routes,
                complex: stations[members[0]].complex,
            }
        })
        .collect()
}

/// A subway's lines as lane features, each with its route's `color-light`, `color-dark` and its
/// `lane`: splined in ground units, then cut where the lane changes.
pub fn subway_line_features(subway: &Subway) -> Vec<u8> {
    // Lanes are measured at the middle latitude of the stations as the map shows them.
    let merged = merge_stations(&subway.stations);
    let latitude = merged
        .get(merged.len() / 2)
        .map_or(0.0, |station| station.lat);
    let routed: Vec<RoutedPolyline<'_>> = subway
        .lines
        .iter()
        .map(|(polyline, route)| RoutedPolyline {
            polyline,
            route: *route,
        })
        .collect();
    let ribbons = lane_ribbons(
        &routed,
        LaneOptions {
            cell_meters: TRUNK_CELL_M,
            blend_meters: LANE_BLEND_M,
            latitude,
        },
    );
    let mut colors = LineColors::default();
    let mut collection = FeatureCollection::new();
    for ((polyline, route), ribbon) in subway.lines.iter().zip(&ribbons) {
        let color = subway
            .routes
            .get(*route)
            .map_or(NEUTRAL_COLOR, |route| route.color.as_str());
        let path = densify_lanes(
            &polyline.lngs,
            &polyline.lats,
            &ribbon.lanes,
            Densify {
                shape: spline_path,
                zoom: SUBWAY_LANES_FULL_ZOOM,
                cell_meters: TRUNK_CELL_M,
                step_meters: STEP_M,
                latitude,
            },
        );
        let sense = ribbon_sense(
            &polyline.lngs,
            &polyline.lats,
            &ribbon.normal_x,
            &ribbon.normal_y,
        );
        let light = colors.line(color, Theme::Light);
        let dark = colors.line(color, Theme::Dark);
        lane_features(
            &mut collection,
            &path,
            sense,
            &[
                ("color-light", Property::Text(&light)),
                ("color-dark", Property::Text(&dark)),
            ],
        );
    }
    collection.finish()
}

// One route's bullet: its fill, its letter color by day, its name, and whether it is an express.
struct RouteBullet<'a> {
    color: &'a str,
    text_color: &'a str,
    text: &'a str,
    diamond: bool,
}

// The MTA signs express routes (6X, FX, 7X) as a diamond around the plain name, never as "6X".
fn route_bullets(routes: &[Route]) -> Vec<RouteBullet<'_>> {
    routes
        .iter()
        .map(|route| {
            let plain = route.short_name.strip_suffix('X');
            let diamond =
                plain.is_some_and(|plain| routes.iter().any(|other| other.short_name == plain));
            RouteBullet {
                color: &route.color,
                text_color: &route.text_color,
                text: if diamond {
                    plain.unwrap_or_default()
                } else {
                    &route.short_name
                },
                diamond,
            }
        })
        .collect()
}

// Every express stop is also a local stop, so the diamond alone says both.
fn fold_express_pairs(indices: &[usize], routes: &[Route]) -> Vec<usize> {
    let expressed: Vec<&str> = indices
        .iter()
        .filter_map(|&index| routes.get(index))
        .filter_map(|route| route.short_name.strip_suffix('X'))
        .collect();
    indices
        .iter()
        .copied()
        .filter(|&index| {
            routes
                .get(index)
                .is_none_or(|route| !expressed.contains(&route.short_name.as_str()))
        })
        .collect()
}

// A station on two trunks is neither's color, so only a single shared color is used.
fn station_ring<'a>(station: &Station, routes: &'a [Route]) -> &'a str {
    let mut colors: Vec<&str> = Vec::new();
    for (index, route) in routes.iter().enumerate() {
        if index < 32
            && station.routes & (1 << index) != 0
            && !colors.contains(&route.color.as_str())
        {
            colors.push(&route.color);
        }
    }
    match colors.as_slice() {
        [color] => color,
        _ => NEUTRAL_COLOR,
    }
}

struct Marker {
    lng: f64,
    lat: f64,
    name: String,
    routes: Vec<usize>,
    ring: String,
}

fn station_markers(subway: &Subway) -> Vec<Marker> {
    merge_stations(&subway.stations)
        .into_iter()
        .map(|station| Marker {
            routes: fold_express_pairs(&route_indices(station.routes), &subway.routes),
            ring: station_ring(&station, &subway.routes).to_owned(),
            lng: station.lng,
            lat: station.lat,
            name: station.name,
        })
        .collect()
}

// A block of bullets' size at the largest bullet, in px: rows wrap at BULLETS_PER_ROW.
struct BulletBlock {
    pitch: f64,
    rows: usize,
    half_width: f64,
    half_height: f64,
}

fn bullet_block(count: usize) -> BulletBlock {
    let pitch = BULLET_DIAMETER_PX + BULLET_GAP_PX;
    let rows = count.div_ceil(BULLETS_PER_ROW);
    BulletBlock {
        pitch,
        rows,
        half_width: (count.min(BULLETS_PER_ROW) as f64 * pitch - BULLET_GAP_PX) / 2.0,
        half_height: (rows as f64 * pitch - BULLET_GAP_PX) / 2.0,
    }
}

fn bullet_image_id(region: &str, routes: &[usize]) -> String {
    let joined: Vec<String> = routes.iter().map(usize::to_string).collect();
    format!("bullets-{region}-{}", joined.join("-"))
}

fn name_offset(count: usize, scale: f64) -> [f64; 2] {
    let BulletBlock {
        half_width,
        half_height,
        ..
    } = bullet_block(count);
    [
        (half_width * scale + NAME_GAP_PX) / NAME_SIZE,
        (half_height * scale) / NAME_SIZE,
    ]
}

/// A subway's station markers as point features, each with its shown `name`, its `rank`
/// (busiest first), the id of its `bullets` image ("" where no route calls), its ring color per
/// theme (`ring-light`, `ring-dark`) and its name's offset in ems with the smallest and largest
/// bullets (`offset-small`, `offset-large`).
pub fn station_features(region: &str, subway: &Subway) -> Vec<u8> {
    let markers = station_markers(subway);
    // Stable, so equally busy stations keep the file's order.
    let mut busiest_first: Vec<usize> = (0..markers.len()).collect();
    busiest_first
        .sort_by(|&left, &right| markers[right].routes.len().cmp(&markers[left].routes.len()));
    let mut ranks = vec![0; markers.len()];
    for (rank, &index) in busiest_first.iter().enumerate() {
        ranks[index] = rank;
    }
    let mut colors = LineColors::default();
    let mut collection = FeatureCollection::new();
    let small_scale = BULLET_SMALL_DIAMETER_PX / BULLET_DIAMETER_PX;
    for (marker, rank) in markers.iter().zip(ranks) {
        let name = shown_name(&marker.name);
        let bullets = if marker.routes.is_empty() {
            String::new()
        } else {
            bullet_image_id(region, &marker.routes)
        };
        let ring_light = colors.line(&marker.ring, Theme::Light);
        let ring_dark = colors.line(&marker.ring, Theme::Dark);
        collection.point(
            marker.lng,
            marker.lat,
            &[
                ("name", Property::Text(&name)),
                ("rank", Property::Number(rank as f64)),
                ("bullets", Property::Text(&bullets)),
                ("ring-light", Property::Text(&ring_light)),
                ("ring-dark", Property::Text(&ring_dark)),
                (
                    "offset-small",
                    Property::Pair(name_offset(marker.routes.len(), small_scale)),
                ),
                (
                    "offset-large",
                    Property::Pair(name_offset(marker.routes.len(), 1.0)),
                ),
            ],
        );
    }
    collection.finish()
}

/// A bullet's route name as set inside it.
#[derive(Clone, Debug, PartialEq)]
pub struct BulletLabel {
    /// The one or two characters shown.
    pub text: String,
    /// The letters' color, `#rrggbb`.
    pub color: String,
    /// The font size in px.
    pub size: f64,
    /// The widest the text may be set, in px; wider text is squeezed horizontally to fit.
    pub room: f64,
}

/// One route's bullet within a bullet image.
#[derive(Clone, Debug, PartialEq)]
pub struct Bullet {
    /// The bullet's center right of the image's center, in px.
    pub x: f64,
    /// The bullet's center below the image's center, in px.
    pub y: f64,
    /// A diamond (an express route) rather than a circle; either spans [`BULLET_DIAMETER_PX`].
    pub diamond: bool,
    /// The fill, `#rrggbb`.
    pub fill: String,
    /// The name inside it, or `None` for a route named in more than two characters or not at all.
    pub label: Option<BulletLabel>,
}

/// One block of bullets the station features name.
#[derive(Clone, Debug, PartialEq)]
pub struct BulletImage {
    /// The id a station feature's `bullets` property names.
    pub id: String,
    /// The image's width in px at ratio 1 (the block plus its outline).
    pub width: f64,
    /// The image's height in px at ratio 1.
    pub height: f64,
    /// Its bullets, in drawing order.
    pub bullets: Vec<Bullet>,
}

/// Every block of bullets the region's station features name, each once, drawn for `theme`.
pub fn station_bullets(region: &str, subway: &Subway, theme: Theme) -> Vec<BulletImage> {
    let route_bullets = route_bullets(&subway.routes);
    let mut colors = LineColors::default();
    let mut images: Vec<BulletImage> = Vec::new();
    for marker in station_markers(subway) {
        let id = bullet_image_id(region, &marker.routes);
        if marker.routes.is_empty() || images.iter().any(|image| image.id == id) {
            continue;
        }
        let BulletBlock {
            pitch,
            rows,
            half_width,
            half_height,
        } = bullet_block(marker.routes.len());
        let radius = BULLET_DIAMETER_PX / 2.0;
        let mut bullets = Vec::with_capacity(marker.routes.len());
        for row in 0..rows {
            let in_row = &marker.routes
                [row * BULLETS_PER_ROW..((row + 1) * BULLETS_PER_ROW).min(marker.routes.len())];
            // Each row is centered on its own, so a short last row sits under the middle.
            let left = -(in_row.len() as f64 * pitch - BULLET_GAP_PX) / 2.0 + radius;
            let row_y = -half_height + radius + row as f64 * pitch;
            for (column, &index) in in_row.iter().enumerate() {
                let bullet = route_bullets.get(index);
                let label = bullet.and_then(|bullet| {
                    let length = js_length(bullet.text);
                    if length == 0 || length > BULLET_MAX_TEXT_CHARS {
                        None
                    } else {
                        Some(BulletLabel {
                            text: bullet.text.to_owned(),
                            color: colors.letter(bullet.color, bullet.text_color, theme),
                            size: BULLET_DIAMETER_PX
                                * if length > 1 {
                                    BULLET_PAIR_TEXT_SIZE
                                } else {
                                    BULLET_TEXT_SIZE
                                },
                            room: BULLET_DIAMETER_PX
                                * if bullet.diamond {
                                    DIAMOND_TEXT_WIDTH
                                } else {
                                    BULLET_TEXT_WIDTH
                                },
                        })
                    }
                });
                bullets.push(Bullet {
                    x: left + column as f64 * pitch,
                    y: row_y,
                    diamond: bullet.is_some_and(|bullet| bullet.diamond),
                    fill: colors.line(bullet.map_or(NEUTRAL_COLOR, |bullet| bullet.color), theme),
                    label,
                });
            }
        }
        images.push(BulletImage {
            id,
            width: 2.0 * (half_width + BULLET_OUTLINE_PX),
            height: 2.0 * (half_height + BULLET_OUTLINE_PX),
            bullets,
        });
    }
    images
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direction_suffixes_and_spaces_are_dropped() {
        assert_eq!(canonical_name("Castro Station Outbound"), "Castro Station");
        assert_eq!(canonical_name("Embarcadero/INBD"), "Embarcadero");
        assert_eq!(canonical_name("Market St & 5th  St"), "Market St & 5th St");
        assert_eq!(canonical_name("Downtown Berkeley"), "Downtown Berkeley");
        assert_eq!(canonical_name("Uptown"), "Uptown");
        assert_eq!(canonical_name("Westbound"), "Westbound");
    }

    fn station(lng: f64, name: &str, routes: u32, complex: u32) -> Station {
        Station {
            lng,
            lat: 40.0,
            name: name.to_owned(),
            routes,
            complex,
        }
    }

    #[test]
    fn stations_merge_by_place_and_name_unless_transfers_say_otherwise() {
        let meter = 1.0 / (METERS_PER_DEGREE_LAT * (40.0_f64.to_radians()).cos());
        let merged = merge_stations(&[
            station(0.0, "Church St Inbound", 1, 0),
            station(100.0 * meter, "Church St", 0b110, 0),
            station(1000.0 * meter, "Rector St", 1, 7),
            station(1040.0 * meter, "Rector St", 2, 8),
        ]);
        assert_eq!(merged.len(), 3);
        assert_eq!(merged[0].name, "Church St");
        assert_eq!(merged[0].routes, 0b111);
        assert_eq!(merged[0].lng, 50.0 * meter);
    }

    fn route(short_name: &str) -> Route {
        Route {
            color: "#00933c".to_owned(),
            text_color: "#ffffff".to_owned(),
            short_name: short_name.to_owned(),
        }
    }

    #[test]
    fn express_routes_fold_into_a_diamond() {
        let routes = [route("6"), route("6X"), route("GS")];
        assert_eq!(fold_express_pairs(&[0, 1, 2], &routes), [1, 2]);
        let bullets = route_bullets(&routes);
        assert!(bullets[1].diamond);
        assert_eq!(bullets[1].text, "6");
        assert!(!bullets[2].diamond);
        assert_eq!(bullet_block(5).rows, 2);
        assert_eq!(name_offset(1, 1.0), [1.0, 8.0 / NAME_SIZE]);
    }

    #[test]
    fn bullets_wrap_four_to_a_row_each_row_centered() {
        let subway = Subway {
            routes: ["A", "C", "E", "B", "D", "Shuttle"]
                .into_iter()
                .map(route)
                .collect(),
            lines: Vec::new(),
            stations: vec![station(0.0, "Big", 0b11_1111, 0)],
        };
        let images = station_bullets("nyc", &subway, Theme::Light);
        assert_eq!(images.len(), 1);
        let image = &images[0];
        assert_eq!(image.id, "bullets-nyc-0-1-2-3-4-5");
        assert_eq!((image.width, image.height), (70.5, 35.5));
        let centers: Vec<(f64, f64)> = image
            .bullets
            .iter()
            .map(|bullet| (bullet.x, bullet.y))
            .collect();
        assert_eq!(
            centers,
            [
                (-26.25, -8.75),
                (-8.75, -8.75),
                (8.75, -8.75),
                (26.25, -8.75),
                (-8.75, 8.75),
                (8.75, 8.75)
            ]
        );
        let label = image.bullets[0].label.as_ref().expect("A is named");
        assert_eq!((label.size, label.room), (12.48, 13.12));
        assert!(image.bullets[5].label.is_none());
    }
}
