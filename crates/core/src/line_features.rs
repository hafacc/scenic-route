//! Ferry crossings in lanes as the map's GeoJSON: a port of `web/src/map/lines.ts`, with
//! `routeStyles` (`web/src/tiles/ferry-routes.ts`).

use crate::bytes::Reader;
use crate::error::DecodeError;
use crate::lanes::{
    Densify, LaneOptions, RoutedPolyline, densify_lanes, lane_features, lane_ribbons, ribbon_sense,
    rounded_path,
};
use crate::overlay_json::{FeatureCollection, Property};
use crate::polylines::{Grid, Polyline, read_names, read_polyline};

// Routes sharing water share its track; the SI Ferry and St. George are 100+ m apart.
const LANE_CELL_M: f64 = 60.0;
// Long enough that a route joining a bundle changes lane over open water.
const LANE_BLEND_M: f64 = 400.0;
// The ferry lanes' full zoom (`FERRY_LANES` in lines.ts), where the fillets' pixels are meant.
const FERRY_LANES_FULL_ZOOM: u32 = 14;
// About 25 steps to a blend, so each sideways step is a tenth of a pixel.
const FERRY_STEP_M: f64 = LANE_BLEND_M / 25.0;
// The ferry layer's own color, for a route the table below doesn't name.
const FERRY_COLOR_LIGHT: &str = "#2563eb";
const FERRY_COLOR_DARK: &str = "#60a5fa";
// Each feed's GTFS `route_color` by `route_long_name`.
const ROUTE_COLORS: [(&str, &str); 12] = [
    ("Astoria", "#ff6b00"),
    ("East River", "#00839c"),
    ("Governors Island Shuttle", "#9795a0"),
    ("Rockaway Rocket", "#ff8672"),
    ("Rockaway-Soundview", "#4e008e"),
    ("South Brooklyn", "#ffd100"),
    ("St. George", "#d0006f"),
    ("Staten Island Ferry", "#ff8330"),
    ("Alameda Seaplane", "#df7a1c"),
    ("Harbor Bay", "#c74a5d"),
    ("Oakland & Alameda", "#4fab47"),
    ("Oakland Alameda Water Shuttle", "#ffd400"),
];

const NO_GEOMETRY: u32 = 0xffff_ffff;
const NO_ROUTE: u16 = 0xffff;
const STOP_BYTES: usize = 12;
const SEGMENT_BYTES: usize = 20;

struct Ferries {
    polylines: Vec<Polyline>,
    routes: Vec<Option<String>>,
}

// FERR, binfmt.rs read_ferries' layout; a segment with no shape runs straight between its stops.
fn decode_ferries(bytes: &[u8]) -> Result<Ferries, DecodeError> {
    let reader = Reader::new(bytes, "FERR ferries");
    let header_bytes = usize::from(reader.u16(6)?);
    let stop_count = reader.usize(8)?;
    let segment_count = reader.usize(12)?;
    let grid = Grid::read(&reader)?;
    let geometry_offset = reader.usize(40)?;
    let names = read_names(&reader, reader.usize(48)?)?;

    let stop = |index: usize| -> Result<[f64; 2], DecodeError> {
        if index >= stop_count {
            return Err(DecodeError::Invalid(format!(
                "a ferry segment names stop {index} of {stop_count}"
            )));
        }
        let record = header_bytes + index * STOP_BYTES;
        let quantized = |at: usize| -> Result<f64, DecodeError> {
            Ok(f64::from(i32::from_le_bytes(
                reader
                    .slice(at, 4)?
                    .try_into()
                    .map_err(|_| DecodeError::Truncated {
                        what: "FERR ferries",
                    })?,
            )))
        };
        Ok([
            grid.origin_lng + quantized(record)? * grid.scale,
            grid.origin_lat + quantized(record + 4)? * grid.scale,
        ])
    };

    let segment_table = header_bytes + stop_count * STOP_BYTES;
    let mut ferries = Ferries {
        polylines: Vec::new(),
        routes: Vec::new(),
    };
    for segment in 0..segment_count {
        let record = segment_table + segment * SEGMENT_BYTES;
        let stop_a = reader.usize(record)?;
        let stop_b = reader.usize(record + 4)?;
        let shape_offset = reader.u32(record + 12)?;
        let shape_count = usize::from(reader.u16(record + 16)?);
        let route_name = reader.u16(record + 18)?;
        ferries.routes.push(if route_name == NO_ROUTE {
            None
        } else {
            names.get(usize::from(route_name)).cloned()
        });
        ferries.polylines.push(if shape_offset == NO_GEOMETRY {
            let [lng_a, lat_a] = stop(stop_a)?;
            let [lng_b, lat_b] = stop(stop_b)?;
            Polyline {
                lngs: vec![lng_a, lng_b],
                lats: vec![lat_a, lat_b],
            }
        } else {
            let mut cursor = geometry_offset + shape_offset as usize;
            read_polyline(&reader, &mut cursor, shape_count, grid)?
        });
    }
    Ok(ferries)
}

// The latitude the ferries' lane grid is measured at.
fn mid_latitude(polylines: &[Polyline]) -> f64 {
    let mut sum = 0.0;
    for polyline in polylines {
        sum += polyline.lats.first().copied().unwrap_or(f64::NAN);
    }
    if polylines.is_empty() {
        0.0
    } else {
        sum / polylines.len() as f64
    }
}

// Each route's color (None for the layer's) and lane-stacking index: routes indexed in sorted
// name order, unnamed segments sharing the last index.
fn route_styles(routes: &[Option<String>]) -> Vec<(Option<&'static str>, usize)> {
    let mut named: Vec<&str> = routes.iter().flatten().map(String::as_str).collect();
    named.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
    named.dedup();
    routes
        .iter()
        .map(|route| match route {
            None => (None, named.len()),
            Some(route) => (
                ROUTE_COLORS
                    .iter()
                    .find(|(name, _)| name == route)
                    .map(|(_, color)| *color),
                named
                    .iter()
                    .position(|name| name == route)
                    .unwrap_or(named.len()),
            ),
        })
        .collect()
}

/// A FERR blob's crossings as lane features, each with its route's `color-light`,
/// `color-dark` and its `lane`.
pub fn ferry_features(bytes: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let Ferries { polylines, routes } = decode_ferries(bytes)?;
    let latitude = mid_latitude(&polylines);
    let styles = route_styles(&routes);
    let routed: Vec<RoutedPolyline<'_>> = polylines
        .iter()
        .zip(&styles)
        .map(|(polyline, &(_, route))| RoutedPolyline { polyline, route })
        .collect();
    let ribbons = lane_ribbons(
        &routed,
        LaneOptions {
            cell_meters: LANE_CELL_M,
            blend_meters: LANE_BLEND_M,
            latitude,
        },
    );
    let mut collection = FeatureCollection::new();
    for ((polyline, ribbon), &(color, _)) in polylines.iter().zip(&ribbons).zip(&styles) {
        let path = densify_lanes(
            &polyline.lngs,
            &polyline.lats,
            &ribbon.lanes,
            Densify {
                shape: rounded_path,
                zoom: FERRY_LANES_FULL_ZOOM,
                cell_meters: LANE_CELL_M,
                step_meters: FERRY_STEP_M,
                latitude,
            },
        );
        let sense = ribbon_sense(
            &polyline.lngs,
            &polyline.lats,
            &ribbon.normal_x,
            &ribbon.normal_y,
        );
        lane_features(
            &mut collection,
            &path,
            sense,
            &[
                (
                    "color-light",
                    Property::Text(color.unwrap_or(FERRY_COLOR_LIGHT)),
                ),
                (
                    "color-dark",
                    Property::Text(color.unwrap_or(FERRY_COLOR_DARK)),
                ),
            ],
        );
    }
    Ok(collection.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn routes_index_by_sorted_name() {
        let styles = route_styles(&[
            Some("St. George".to_owned()),
            None,
            Some("Astoria".to_owned()),
            Some("Unlisted".to_owned()),
        ]);
        assert_eq!(
            styles,
            [
                (Some("#d0006f"), 1),
                (None, 3),
                (Some("#ff6b00"), 0),
                (None, 2)
            ]
        );
    }
}
