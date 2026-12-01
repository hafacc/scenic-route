//! Sidewalk widths, margins and tile scales, as the web sizes its street-score sidewalks
//! (`web/src/map/street-score.ts`), shared by the device-made tiles and washes drawn along them.

use crate::TileId;

/// How many bits of a density byte the color drops: a byte's level is `byte >> LEVEL_BITS`.
pub const LEVEL_BITS: u32 = 3;

/// The density levels drawn.
pub const STREET_LEVELS: usize = 256 >> LEVEL_BITS;

// Density bytes per vertex: left sidewalk then right.
const SIDES: usize = 2;
// The most a chunk's one byte of decimeters can offset a sidewalk.
const MAX_OFFSET_METERS: f64 = 25.5;
const TILE_PIXELS: f64 = 256.0;
const MIN_ZOOM: f64 = 13.0;
const BASE_WIDTH: f64 = 1.5;
const WIDTH_PER_ZOOM: f64 = 1.32;
const EARTH_RADIUS: f64 = 6_378_137.0;
const TRANSFORM_SCALE: f64 = 0.5 / (std::f64::consts::PI * EARTH_RADIUS);
const DEGREES_PER_RADIAN: f64 = 180.0 / std::f64::consts::PI;
const EQUATOR_METERS_PER_PX: f64 = 156_543.033_92;

/// A sidewalk line's width in px at a tile zoom: about 1.5 px at z13 and 5 px at z17.
pub fn street_width(tile_zoom: f64) -> f64 {
    BASE_WIDTH * libm::pow(WIDTH_PER_ZOOM, tile_zoom - MIN_ZOOM)
}

/// The latitude at `y` 256-pixel tile pixels down at `zoom`, as the web's `unproject` reads it.
pub(crate) fn unproject_lat(y: f64, zoom: u32) -> f64 {
    let scale = TILE_PIXELS * 2_f64.powi(zoom as i32);
    let mercator_y = (y / scale - 0.5) / -TRANSFORM_SCALE;
    (2.0 * libm::atan(libm::exp(mercator_y / EARTH_RADIUS)) - std::f64::consts::PI / 2.0)
        * DEGREES_PER_RADIAN
}

/// The longitude at `x` 256-pixel tile pixels across at `zoom`.
pub(crate) fn unproject_lng(x: f64, zoom: u32) -> f64 {
    let scale = TILE_PIXELS * 2_f64.powi(zoom as i32);
    let mercator_x = (x / scale - 0.5) / TRANSFORM_SCALE;
    (mercator_x * DEGREES_PER_RADIAN) / EARTH_RADIUS
}

/// The latitude of a tile's center.
pub(crate) fn center_lat(tile: TileId) -> f64 {
    unproject_lat((f64::from(tile.y) + 0.5) * TILE_PIXELS, tile.z)
}

fn equator_scale(latitude: f64) -> f64 {
    EQUATOR_METERS_PER_PX * libm::cos((latitude * std::f64::consts::PI) / 180.0)
}

/// Meters on the ground per tile pixel at a tile's center.
pub(crate) fn tile_meters_per_pixel(tile: TileId) -> f64 {
    equator_scale(center_lat(tile)) / 2_f64.powi(tile.z as i32)
}

/// A length in meters as px at tile zoom 0 at `latitude`: the unit the style scales by `2^z`.
pub(crate) fn px_at_z0(meters: f64, latitude: f64) -> f64 {
    meters / equator_scale(latitude)
}

/// How far past a tile's edge, in px, a neighbor chunk's sidewalk can reach into it: a width plus
/// the widest offset. Read the chunks of [`crate::chunks_around`] with it.
pub fn sidewalk_margin(tile: TileId) -> f64 {
    let width = street_width(f64::from(tile.z));
    width + (MAX_OFFSET_METERS / tile_meters_per_pixel(tile)).max(width)
}

/// The density level a piece between two vertices draws at, on one side.
pub(crate) fn piece_level(densities: &[u8], piece: usize, side: usize) -> usize {
    (usize::from(densities[SIDES * piece + side])
        + usize::from(densities[SIDES * (piece + 1) + side]))
        >> (LEVEL_BITS + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    // From web/: chunksAround and the street widths of src/map/street-score.ts.
    #[test]
    fn widths_and_margins_match_the_web() {
        assert_eq!(street_width(13.0), 1.5);
        assert_eq!(street_width(17.0), 4.553_936_640_000_001);
        let tile = TileId {
            z: 12,
            x: 1206,
            y: 1539,
        };
        assert_eq!(sidewalk_margin(tile), 2.272_727_272_727_272_5);
        assert_eq!(tile_meters_per_pixel(tile), 28.954_202_397_643_318);
    }

    #[test]
    fn a_piece_takes_the_mean_level_of_its_ends() {
        // Levels per piece: left 2, 2, 1; right 4, 4, 4.
        let densities = [16, 32, 16, 32, 16, 32, 0, 32];
        assert_eq!(piece_level(&densities, 0, 0), 2);
        assert_eq!(piece_level(&densities, 2, 0), 1);
        assert_eq!(piece_level(&densities, 0, 1), 4);
    }
}
