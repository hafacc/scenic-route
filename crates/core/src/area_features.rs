//! Historic districts as the map's GeoJSON: a port of `decodePolygons` and
//! `areaFeatures` in `web/src/map/areas.ts`.
//!
//! The web splits a polygon of several rings into outers and holes with polygon-clipping's
//! exclusive-or; this fills the rings even-odd with `i_overlay`, which draws the same area but
//! may start, order and split rings differently.

use i_overlay::core::fill_rule::FillRule;
use i_overlay::float::simplify::SimplifyShape;

use crate::bytes::Reader;
use crate::error::DecodeError;
use crate::overlay_json::FeatureCollection;
use crate::polylines::{Grid, Polyline, read_polyline};

/// Reads the encodePolygons layout (`web/scripts/geometry.ts`): per polygon, its rings.
fn decode_polygons(bytes: &[u8]) -> Result<Vec<Vec<Polyline>>, DecodeError> {
    let reader = Reader::new(bytes, "area polygons");
    let count = reader.usize(8)?;
    let grid = Grid::read(&reader)?;
    let mut cursor = usize::from(reader.u16(6)?);
    let mut polygons = Vec::with_capacity(count.min(bytes.len() / 2));
    for _ in 0..count {
        let ring_count = usize::from(reader.u16(cursor)?);
        cursor += 2;
        let mut rings = Vec::with_capacity(ring_count);
        for _ in 0..ring_count {
            let vertices = reader.usize(cursor)?;
            cursor += 4;
            rings.push(read_polyline(&reader, &mut cursor, vertices, grid)?);
        }
        polygons.push(rings);
    }
    Ok(polygons)
}

fn closed_ring(Polyline { lngs, lats }: &Polyline) -> Vec<[f64; 2]> {
    let mut ring: Vec<[f64; 2]> = lngs
        .iter()
        .zip(lats)
        .map(|(&lng, &lat)| [lng, lat])
        .collect();
    if ring.first() != ring.last() {
        ring.push(ring[0]);
    }
    ring
}

fn signed_area(ring: &[[f64; 2]]) -> f64 {
    let mut doubled = 0.0;
    for pair in ring.windows(2) {
        let [[lng_a, lat_a], [lng_b, lat_b]] = [pair[0], pair[1]];
        doubled += lng_a * lat_b - lng_b * lat_a;
    }
    doubled / 2.0
}

/// The even-odd fill of `rings` as polygons of an outer ring (counterclockwise) and its holes
/// (clockwise), each ring closed.
fn even_odd(rings: &[Vec<[f64; 2]>]) -> Vec<Vec<Vec<[f64; 2]>>> {
    let open: Vec<Vec<[f64; 2]>> = rings
        .iter()
        .map(|ring| ring[..ring.len() - 1].to_vec())
        .collect();
    open.simplify_shape_as::<i64>(FillRule::EvenOdd)
        .into_iter()
        .map(|shape| {
            shape
                .into_iter()
                .map(|mut contour| {
                    if let Some(&first) = contour.first() {
                        contour.push(first);
                    }
                    contour
                })
                .collect()
        })
        .collect()
}

/// An area blob's features, one per polygon with a ring of three or more vertices: a Polygon
/// turned counterclockwise when it has one such ring, else the rings' even-odd fill as a
/// MultiPolygon. No properties.
pub fn area_features(bytes: &[u8]) -> Result<Vec<u8>, DecodeError> {
    let mut collection = FeatureCollection::new();
    for rings in decode_polygons(bytes)? {
        let closed: Vec<Vec<[f64; 2]>> = rings
            .iter()
            .filter(|ring| ring.lngs.len() >= 3)
            .map(closed_ring)
            .collect();
        match closed.as_slice() {
            [] => {}
            [ring] => {
                let mut ring = ring.clone();
                if signed_area(&ring) < 0.0 {
                    ring.reverse();
                }
                collection.polygon(&[ring], &[]);
            }
            _ => collection.multi_polygon(&even_odd(&closed), &[]),
        }
    }
    Ok(collection.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    // An area blob of polygons, each a list of rings of grid points.
    fn blob(polygons: &[Vec<Vec<(i32, i32)>>]) -> Vec<u8> {
        let mut bytes = vec![0_u8; 40];
        bytes[6..8].copy_from_slice(&40_u16.to_le_bytes());
        bytes[8..12].copy_from_slice(&(polygons.len() as u32).to_le_bytes());
        bytes[32..40].copy_from_slice(&1.0_f64.to_le_bytes());
        for rings in polygons {
            bytes.extend_from_slice(&(rings.len() as u16).to_le_bytes());
            for ring in rings {
                bytes.extend_from_slice(&(ring.len() as u32).to_le_bytes());
                let mut last = (0, 0);
                for &(x, y) in ring {
                    for delta in [x - last.0, y - last.1] {
                        bytes.push(((delta << 1) ^ (delta >> 31)) as u8);
                    }
                    last = (x, y);
                }
            }
        }
        bytes
    }

    #[test]
    fn a_single_ring_turns_counterclockwise_and_closes() {
        let clockwise = vec![vec![(0, 0), (0, 2), (2, 2), (2, 0)]];
        let json = area_features(&blob(&[clockwise, vec![vec![(0, 0), (1, 1)]]])).expect("read");
        let value: serde_json::Value = serde_json::from_slice(&json).expect("JSON");
        assert_eq!(value["features"].as_array().map(Vec::len), Some(1));
        assert_eq!(value["features"][0]["geometry"]["type"], "Polygon");
        let ring: Vec<[f64; 2]> =
            serde_json::from_value(value["features"][0]["geometry"]["coordinates"][0].clone())
                .expect("a ring");
        assert_eq!(
            ring,
            [[0.0, 0.0], [2.0, 0.0], [2.0, 2.0], [0.0, 2.0], [0.0, 0.0]]
        );
    }

    #[test]
    fn rings_fill_even_odd() {
        let outer = vec![(0, 0), (0, 4), (4, 4), (4, 0)];
        let hole = vec![(1, 1), (3, 1), (3, 3), (1, 3)];
        let island = vec![(10, 10), (11, 10), (11, 11)];
        let json = area_features(&blob(&[vec![outer, hole, island]])).expect("read");
        let value: serde_json::Value = serde_json::from_slice(&json).expect("JSON");
        let geometry = &value["features"][0]["geometry"];
        assert_eq!(geometry["type"], "MultiPolygon");
        let polygons = geometry["coordinates"].as_array().expect("polygons");
        assert_eq!(polygons.len(), 2);
        let ring = |polygon: usize, ring: usize| -> Vec<[f64; 2]> {
            serde_json::from_value(polygons[polygon][ring].clone()).expect("a ring")
        };
        let square = polygons
            .iter()
            .position(|polygon| polygon.as_array().map(Vec::len) == Some(2))
            .expect("the square with its hole");
        assert_eq!(signed_area(&ring(square, 0)), 16.0);
        assert_eq!(signed_area(&ring(square, 1)), -4.0);
        assert_eq!(signed_area(&ring(1 - square, 0)), 0.5);
        assert!(area_features(&blob(&[vec![vec![(0, 0), (1, 1), (2, 0)]]])[..50]).is_err());
    }
}
